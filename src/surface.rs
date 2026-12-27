//! The island's window contents: one small bitmap handed to the desktop compositor.
//! It grows with the island and is given back when the island shrinks.

use crate::gfx::{Canvas, Rect};
use windows::System::DispatcherQueue;
use windows::UI::Composition::Desktop::DesktopWindowTarget;
use windows::UI::Composition::{CompositionRoundedRectangleGeometry, Compositor, SpriteVisual};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_HOSTBACKDROPBRUSH, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
use windows::Win32::System::WinRT::{DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT, DispatcherQueueOptions};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HRESULT, Interface, PCWSTR, s, w};
use windows_numerics::{Vector2, Vector3};

pub struct Surface {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    w: i32,
    h: i32,
}

impl Surface {
    pub fn new() -> Surface {
        let dc = unsafe { CreateCompatibleDC(None) };
        Surface { dc, bmp: HBITMAP::default(), old: HGDIOBJ::default(), bits: std::ptr::null_mut(), w: 0, h: 0 }
    }

    fn free(&mut self) {
        if !self.bits.is_null() {
            unsafe {
                SelectObject(self.dc, self.old);
                let _ = DeleteObject(self.bmp.into());
            }
            self.bits = std::ptr::null_mut();
            (self.w, self.h) = (0, 0);
        }
    }

    fn fit(&mut self, w: i32, h: i32) -> bool {
        if w <= self.w && h <= self.h {
            return true;
        }
        let (w, h) = ((w.max(self.w) + 63) & !63, (h.max(self.h) + 63) & !63);
        self.free();
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut p = std::ptr::null_mut();
        unsafe {
            let Ok(b) = CreateDIBSection(Some(self.dc), &bi, DIB_RGB_COLORS, &mut p, None, 0) else { return false };
            self.old = SelectObject(self.dc, b.into());
            self.bmp = b;
            self.bits = p as *mut u32;
            (self.w, self.h) = (w, h);
        }
        true
    }

    pub fn paint(&mut self, hwnd: HWND, x: i32, y: i32, w: i32, h: i32, s: f32, only: Option<RECT>, f: impl FnOnce(&mut Canvas)) {
        if !self.fit(w, h) {
            return;
        }
        let px = unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) };
        let mut c = Canvas::new(px, self.w as usize, w, h, s);
        if let Some(r) = only {
            c.clip = [r.left.max(0), r.top.max(0), r.right.min(w), r.bottom.min(h)];
            if c.clip[0] >= c.clip[2] || c.clip[1] >= c.clip[3] {
                return;
            }
        }
        f(&mut c);
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        unsafe {
            // Position, size and pixels change in one step, so nothing can tear.
            let _ = UpdateLayeredWindowIndirect(
                hwnd,
                &UPDATELAYEREDWINDOWINFO {
                    cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
                    hdcDst: HDC::default(),
                    pptDst: &POINT { x, y },
                    psize: &SIZE { cx: w, cy: h },
                    hdcSrc: self.dc,
                    pptSrc: &POINT { x: 0, y: 0 },
                    crKey: COLORREF(0),
                    pblend: &blend,
                    dwFlags: ULW_ALPHA,
                    prcDirty: only.as_ref().map_or(std::ptr::null(), |r| r),
                },
            );
        }
    }

    /// Releases a bitmap that is much larger than what is on screen.
    pub fn trim(&mut self, w: i32, h: i32) {
        if self.w as i64 * self.h as i64 > 2 * (w as i64 + 64) * (h as i64 + 64) {
            self.free();
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.free();
        unsafe {
            let _ = DeleteDC(self.dc);
        }
    }
}

/// The blurred background of the glass themes. Windows draws it: this is an empty
/// window behind the island in which the desktop compositor shows what is under it,
/// blurred and cut to the island's outline. It holds no pixels of its own.
///
/// The window lets clicks through and keeps its size, so an animation only changes
/// numbers in the compositor.
pub struct Backdrop {
    hwnd: HWND,
    compositor: Compositor,
    target: DesktopWindowTarget,
    /// The body and the drop.
    parts: [(SpriteVisual, CompositionRoundedRectangleGeometry); 2],
    /// Place of each part: left (from the middle of the window), top, width, height, radius.
    now: [[f32; 5]; 2],
    /// Middle, top, width and height of the window.
    win: [i32; 4],
}

impl Backdrop {
    /// None where Windows lacks any part of this.
    pub fn new(class: PCWSTR) -> Option<Backdrop> {
        unsafe {
            dispatcher()?;
            let compositor = Compositor::new().ok()?;
            let hwnd = CreateWindowExW(
                // Layered and transparent together make a window that the mouse never hits.
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                class,
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(GetModuleHandleW(None).ok()?.into()),
                None,
            )
            .ok()?;
            let made = allow_blur(hwnd).and_then(|_| Self::shapes(&compositor, hwnd).ok());
            let Some((target, parts)) = made else {
                let _ = DestroyWindow(hwnd);
                return None;
            };
            Some(Backdrop { hwnd, compositor, target, parts, now: [[0.0; 5]; 2], win: [i32::MIN, 0, 0, 0] })
        }
    }

    #[allow(clippy::type_complexity)]
    fn shapes(
        c: &Compositor,
        hwnd: HWND,
    ) -> windows::core::Result<(DesktopWindowTarget, [(SpriteVisual, CompositionRoundedRectangleGeometry); 2])> {
        let target = unsafe { c.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(hwnd, false)? };
        let (root, brush) = (c.CreateContainerVisual()?, c.CreateHostBackdropBrush()?);
        let part = || {
            let (v, g) = (c.CreateSpriteVisual()?, c.CreateRoundedRectangleGeometry()?);
            v.SetBrush(&brush)?;
            v.SetClip(&c.CreateGeometricClipWithGeometry(&g)?)?;
            root.Children()?.InsertAtTop(&v)?;
            windows::core::Result::Ok((v, g))
        };
        let parts = [part()?, part()?];
        target.SetRoot(&root)?;
        Ok((target, parts))
    }

    /// Follows the island. `body` and `drop` (center and radius of the second activity) are
    /// measured from the corner of the island's window at `x`, `y`.
    ///
    /// Call it right before the island's new picture goes out and again right after, with
    /// `painted` set. Whatever shrinks does so before and whatever grows does so after,
    /// so the blur never shows outside of the island.
    #[allow(clippy::too_many_arguments)]
    pub fn place(&mut self, island: HWND, x: i32, y: i32, body: Rect, rad: f32, drop: Option<(f32, f32, f32)>, s: f32, painted: bool) {
        // A little short, so its edge hides under the bright rim.
        let cut = 0.8 * s.max(1.0);
        // The middle only moves when the island is dragged. Rounding must not count as that.
        let cx = x as f32 + body.cx();
        let mid = if (cx - self.win[0] as f32).abs() <= 1.0 { self.win[0] } else { cx.round() as i32 };
        let left = (x - mid) as f32;
        let b = body.inset(cut);
        let r = (rad.min(body.w / 2.0).min(body.h / 2.0) - cut).max(0.0);
        let mut want = [[left + b.x, b.y, b.w.max(0.0), b.h.max(0.0), r], [0.0; 5]];
        if let Some((dx, dy, dr)) = drop {
            let r = (dr - cut).max(0.0);
            want[1] = [left + dx - r, dy - r, r * 2.0, r * 2.0, r];
        }
        if !painted {
            if (mid, y) != (self.win[0], self.win[1]) {
                return;
            }
            for (w, n) in want.iter_mut().zip(&self.now) {
                let (x0, y0) = (w[0].max(n[0]), w[1].max(n[1]));
                let (x1, y1) = ((w[0] + w[2]).min(n[0] + n[2]), (w[1] + w[3]).min(n[1] + n[3]));
                *w = [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0), w[4].max(n[4])];
            }
        }
        // Room for every page of the island, so the window does not change size while it moves.
        let half = want.iter().map(|p| p[0].abs().max(p[0] + p[2])).fold(320.0 * s, f32::max);
        let deep = want.iter().map(|p| p[1] + p[3]).fold(720.0 * s, f32::max);
        let win = [mid, y, self.win[2].max((half / 64.0).ceil() as i32 * 128), self.win[3].max((deep / 64.0).ceil() as i32 * 64)];
        if win == self.win && want == self.now {
            return;
        }
        let resized = win[2] != self.win[2];
        for ((v, g), (w, n)) in self.parts.iter().zip(want.iter().zip(&self.now)) {
            if w != n || resized {
                let size = Vector2 { X: w[2], Y: w[3] };
                let r = w[4].min(w[2] / 2.0).min(w[3] / 2.0);
                let _ = v.SetOffset(Vector3 { X: (win[2] / 2) as f32 + w[0], Y: w[1], Z: 0.0 });
                let _ = v.SetSize(size);
                let _ = g.SetSize(size);
                let _ = g.SetCornerRadius(Vector2 { X: r, Y: r });
            }
        }
        self.now = want;
        if win != self.win {
            self.win = win;
            let [mid, y, w, h] = win;
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(island), mid - w / 2, y, w, h, SWP_NOACTIVATE | SWP_NOREDRAW | SWP_SHOWWINDOW);
            }
        }
        commit(island);
    }

    /// Back to right behind the island, in case another window came in between.
    pub fn settle(&self, island: HWND) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(island), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOREDRAW | SWP_NOMOVE | SWP_NOSIZE);
        }
    }
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        let _ = self.target.Close();
        let _ = self.compositor.Close();
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

/// The compositor sends its changes when the thread handles messages. Doing that here
/// puts them into the same screen refresh as the island's own picture.
fn commit(island: HWND) {
    let mut m = MSG::default();
    let mut any = false;
    unsafe {
        while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
            if m.message == WM_QUIT {
                PostQuitMessage(m.wParam.0 as i32);
                return;
            }
            any = true;
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        if any {
            // Input may have been queued just now. This keeps the main loop from sleeping on it.
            let _ = PostMessageW(Some(island), WM_NULL, WPARAM(0), LPARAM(0));
        }
    }
}

/// The compositor needs a dispatcher queue on its thread. Loaded by name, so the black
/// theme never pays for it.
fn dispatcher() -> Option<()> {
    if DispatcherQueue::GetForCurrentThread().is_ok() {
        return Some(());
    }
    type Create = unsafe extern "system" fn(DispatcherQueueOptions, *mut *mut core::ffi::c_void) -> HRESULT;
    unsafe {
        let dll = LoadLibraryExW(w!("CoreMessaging.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let f = GetProcAddress(dll, s!("CreateDispatcherQueueController"))?;
        let create: Create = std::mem::transmute(f);
        let o = DispatcherQueueOptions {
            dwSize: size_of::<DispatcherQueueOptions>() as u32,
            threadType: DQTYPE_THREAD_CURRENT,
            apartmentType: DQTAT_COM_NONE,
        };
        // The one reference to the controller is kept for good: the queue lives as long as the thread.
        let mut controller = std::ptr::null_mut();
        create(o, &mut controller).is_ok().then_some(())
    }
}

/// Lets the compositor show what is behind the window: an official switch in Windows 11,
/// the one the Start menu used in Windows 10.
fn allow_blur(hwnd: HWND) -> Option<()> {
    unsafe {
        let on = BOOL(1);
        if DwmSetWindowAttribute(hwnd, DWMWA_USE_HOSTBACKDROPBRUSH, &on as *const _ as _, size_of::<BOOL>() as u32).is_ok() {
            return Some(());
        }
        #[repr(C)]
        struct Accent([u32; 4]);
        #[repr(C)]
        struct Attribute {
            id: u32,
            data: *mut Accent,
            size: usize,
        }
        type Set = unsafe extern "system" fn(HWND, *mut Attribute) -> BOOL;
        let f = GetProcAddress(GetModuleHandleW(w!("user32.dll")).ok()?, s!("SetWindowCompositionAttribute"))?;
        let set: Set = std::mem::transmute(f);
        const HOST_BACKDROP: u32 = 5;
        const ACCENT_POLICY: u32 = 19;
        let mut a = Accent([HOST_BACKDROP, 0, 0, 0]);
        set(hwnd, &mut Attribute { id: ACCENT_POLICY, data: &mut a, size: size_of::<Accent>() }).as_bool().then_some(())
    }
}
