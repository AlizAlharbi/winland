//! Winland, a featherweight dynamic island for Windows.
//!
//! One window, one bitmap, one message loop that sleeps whenever nothing moves.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod audio;
mod calc;
mod discord;
mod event;
mod gfx;
mod icons;
mod index;
mod lang;
mod media;
mod online;
#[cfg(feature = "preview")]
mod preview;
mod privacy;
mod search;
mod shelf;
mod surface;
mod sys;
mod text;
mod view;

use app::{App, MARGIN, View};
use surface::Backdrop;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

const CLASS: PCWSTR = w!("WinlandIsland");
const CLASS_GLASS: PCWSTR = w!("WinlandGlass");
const WM_TRAY: u32 = WM_APP + 2;
const WM_AGAIN: u32 = WM_APP + 3;

/// Everything the window procedure can report. It only queues, the main loop acts,
/// so nested message loops (menus, drag and drop) can never re-enter the app.
enum In {
    Move(i32, i32),
    Leave,
    Down(i32, i32),
    Up(i32, i32),
    Menu,
    Wheel(f32),
    Char(u16),
    /// Key, and whether Ctrl and Shift were down at that moment.
    Key(u16, bool, bool),
    Hotkey(usize),
    Inactive,
    Foreground,
    Screen,
    Theme,
    Power,
    Tray(u32),
    Shell,
    Again,
    Told(String),
}

thread_local! {
    static QUEUE: RefCell<VecDeque<In>> = const { RefCell::new(VecDeque::new()) };
}

/// Marks a `WM_COPYDATA` message as one of ours.
const TELL: usize = 0x574C;

/// Hands a command line such as `--notify "Title" "Text"` to the running island.
/// Returns false when there is none, or the words are not a command.
fn tell(args: &[String]) -> bool {
    let s = args.join("\0");
    unsafe {
        let Ok(h) = FindWindowW(CLASS, None) else { return false };
        // Lets it take the keyboard for `--search`, which only the program in front may pass on.
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let d = COPYDATASTRUCT { dwData: TELL, cbData: s.len() as u32, lpData: s.as_ptr() as *mut _ };
        let mut r = 0;
        SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 2000, Some(&mut r));
        r == 1
    }
}

fn put(i: In) {
    QUEUE.with(|q| q.borrow_mut().push_back(i));
}

unsafe extern "system" fn glass_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(h, m, w, l) }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let xy = || (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
    static TASKBAR: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    match m {
        WM_MOUSEMOVE => put(In::Move(xy().0, xy().1)),
        WM_MOUSELEAVE => put(In::Leave),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => put(In::Down(xy().0, xy().1)),
        WM_LBUTTONUP => put(In::Up(xy().0, xy().1)),
        WM_RBUTTONUP => put(In::Menu),
        WM_MOUSEWHEEL => put(In::Wheel((w.0 >> 16) as i16 as f32 / 120.0)),
        WM_CHAR => put(In::Char(w.0 as u16)),
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let on = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
            put(In::Key(w.0 as u16, on(VK_CONTROL), on(VK_SHIFT)));
            if m == WM_SYSKEYDOWN {
                return unsafe { DefWindowProcW(h, m, w, l) };
            }
        }
        // Alt would otherwise open an invisible system menu and beep.
        WM_SYSCHAR => {}
        WM_HOTKEY => put(In::Hotkey(w.0)),
        WM_ACTIVATE if w.0 & 0xFFFF == 0 => put(In::Inactive),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_DISPLAYCHANGE | WM_DPICHANGED => put(In::Screen),
        WM_SETTINGCHANGE => {
            put(In::Theme);
            put(In::Screen);
        }
        WM_DWMCOLORIZATIONCOLORCHANGED => put(In::Theme),
        WM_POWERBROADCAST => {
            put(In::Power);
            return LRESULT(1);
        }
        WM_TRAY => put(In::Tray(l.0 as u32 & 0xFFFF)),
        WM_AGAIN => put(In::Again),
        WM_COPYDATA => unsafe {
            let d = &*(l.0 as *const COPYDATASTRUCT);
            if d.dwData == TELL && !d.lpData.is_null() && d.cbData < 8192 {
                let b = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
                put(In::Told(String::from_utf8_lossy(b).into_owned()));
                return LRESULT(1);
            }
        },
        WM_QUERYENDSESSION => return LRESULT(1),
        WM_CLOSE => unsafe { PostQuitMessage(0) },
        event::WM_EVENTS => {}
        _ => unsafe {
            if m == *TASKBAR.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated"))) {
                put(In::Shell);
            }
            return DefWindowProcW(h, m, w, l);
        },
    }
    LRESULT(0)
}

unsafe extern "system" fn on_win_event(_: HWINEVENTHOOK, _e: u32, _: HWND, obj: i32, child: i32, _: u32, _: u32) {
    // Only whole windows matter, not carets, menus or controls inside them.
    if obj == OBJID_WINDOW.0 && child == 0 {
        QUEUE.with(|q| {
            let mut q = q.borrow_mut();
            if !matches!(q.back(), Some(In::Foreground)) {
                q.push_back(In::Foreground);
            }
        });
    }
}

/// Follows the window in front: hide under full screen apps, tuck over maximized ones.
struct Watcher {
    front: HWINEVENTHOOK,
    moves: HWINEVENTHOOK,
    who: u32,
}


impl Watcher {
    fn new() -> Watcher {
        let front = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_win_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            )
        };
        Watcher { front, moves: HWINEVENTHOOK::default(), who: 0 }
    }
    /// Listens for moves of the front window's thread only, never system wide.
    fn follow(&mut self, h: HWND) {
        unsafe {
            let mut pid = 0;
            let tid = GetWindowThreadProcessId(h, Some(&mut pid));
            if tid == self.who {
                return;
            }
            if !self.moves.is_invalid() {
                let _ = UnhookWinEvent(self.moves);
                self.moves = HWINEVENTHOOK::default();
            }
            self.who = tid;
            if tid != 0 && pid != GetCurrentProcessId() {
                self.moves = SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(on_win_event),
                    pid,
                    tid,
                    WINEVENT_OUTOFCONTEXT,
                );
            }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        unsafe {
            for h in [self.front, self.moves] {
                if !h.is_invalid() {
                    let _ = UnhookWinEvent(h);
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Over {
    Nothing,
    Maximized,
    FullScreen,
}

fn what_covers(h: HWND, me: HWND, mon: HMONITOR) -> Over {
    unsafe {
        if h.is_invalid() || h == me || MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) != mon {
            return Over::Nothing;
        }
        let mut b = [0u16; 32];
        let n = GetClassNameW(h, &mut b);
        let class = String::from_utf16_lossy(&b[..n as usize]);
        if ["Progman", "WorkerW", "Shell_TrayWnd", "XamlExplorerHostIslandWindow"].contains(&class.as_str()) {
            return Over::Nothing;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() || !IsWindowVisible(h).as_bool() {
            return Over::Nothing;
        }
        let m = mi.rcMonitor;
        let covers = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
        let framed = GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        if IsZoomed(h).as_bool() && framed {
            Over::Maximized
        } else if covers {
            Over::FullScreen
        } else {
            Over::Nothing
        }
    }
}

/// The monitor the island lives on and its place there.
struct Place {
    mon: HMONITOR,
    rect: RECT,
    scale: f32,
    /// Center as a fraction of the monitor's width.
    at: f32,
}

impl Place {
    fn find(cfg: &sys::Config) -> Place {
        let name = cfg.get("monitor").unwrap_or("");
        let mut all: Vec<HMONITOR> = vec![];
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> windows::core::BOOL {
            unsafe { (*(p.0 as *mut Vec<HMONITOR>)).push(m) };
            true.into()
        }
        unsafe {
            let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut all as *mut _ as isize));
            let mon = all
                .into_iter()
                .find(|m| Place::name(*m) == name)
                .unwrap_or_else(|| MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY));
            Place::on(mon, cfg.num("position", 0.5).clamp(0.05, 0.95))
        }
    }
    fn on(mon: HMONITOR, at: f32) -> Place {
        unsafe {
            let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let (mut dx, mut dy) = (96, 96);
            let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            Place { mon, rect: mi.rcMonitor, scale: dx as f32 / 96.0, at }
        }
    }
    fn name(m: HMONITOR) -> String {
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        unsafe {
            let _ = GetMonitorInfoW(m, &mut mi as *mut _ as *mut MONITORINFO);
        }
        let n = mi.szDevice.iter().position(|c| *c == 0).unwrap_or(0);
        String::from_utf16_lossy(&mi.szDevice[..n])
    }
    fn cx(&self) -> f32 {
        self.rect.left as f32 + (self.rect.right - self.rect.left) as f32 * self.at
    }
}

/// Where the bitmap's top left corner goes on the desktop.
fn corner(p: &Place, app: &App, body: gfx::Rect) -> (i32, i32) {
    let x = p.cx() - body.w / 2.0 - MARGIN * p.scale;
    let y = p.rect.top as f32 + (app.top.v - MARGIN) * p.scale;
    (x.round() as i32, y.round() as i32)
}

fn tray_icon() -> HICON {
    // The island itself as the icon: a pill with its drop.
    let n = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let mut px = vec![0u32; (n * n) as usize];
    let k = n as f32 / 16.0;
    {
        let mut c = gfx::Canvas::new(&mut px, n as usize, n, n, k);
        c.clear(gfx::WHITE);
        let body = gfx::Rect::new(0.5 * k, 5.0 * k, 9.5 * k, 6.5 * k);
        c.finish(body, 3.25 * k, 0.0, Some((13.0 * k, 8.25 * k, 2.6 * k)), 0.0, 0.0);
    }
    unsafe {
        let mask = vec![0u8; (((n + 15) / 16) * 2 * n) as usize];
        let color = CreateBitmap(n, n, 1, 32, Some(px.as_ptr() as _));
        let mono = CreateBitmap(n, n, 1, 1, Some(mask.as_ptr() as _));
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mono, hbmColor: color };
        let i = CreateIconIndirect(&info).unwrap_or_default();
        let _ = DeleteObject(color.into());
        let _ = DeleteObject(mono.into());
        i
    }
}

fn tray(hwnd: HWND, add: bool, icon: HICON) {
    let mut d = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    for (d, s) in d.szTip.iter_mut().zip("Winland".encode_utf16()) {
        *d = s;
    }
    unsafe {
        let _ = Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &d);
    }
}

fn tray_menu(hwnd: HWND) -> u32 {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        for (i, t) in [(1, "Open"), (2, "Search"), (3, "Settings"), (0, ""), (4, "Quit Winland")] {
            let _ = AppendMenuW(m, if i == 0 { MF_SEPARATOR } else { MF_STRING }, i, &sys::wide(lang::tr(t)));
        }
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Without this the menu stays open when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY, p.x, p.y, None, hwnd, None);
        let _ = DestroyMenu(m);
        r.0 as u32
    }
}

fn system_accent() -> gfx::Rgb {
    let v = sys::reg_u32("Software\\Microsoft\\Windows\\DWM", "AccentColor").unwrap_or(0xFFD47800);
    let mut c = gfx::Rgb(v as u8, (v >> 8) as u8, (v >> 16) as u8);
    // Some accents are nearly black, and this one has to show on black.
    while c.luma() < 0.36 {
        c = c.mix(gfx::WHITE, 0.12);
    }
    c
}

/// "Transparency effects" in the Windows settings.
fn transparency() -> bool {
    sys::reg_u32("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize", "EnableTransparency") != Some(0)
}

fn calm() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some(&mut on as *mut _ as _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    !on.as_bool()
}

/// Parses "ctrl+alt+m" style shortcuts from the settings file.
fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut m = MOD_NOREPEAT;
    let mut key = None;
    for p in s.split('+').map(|p| p.trim().to_ascii_lowercase()) {
        match p.as_str() {
            "alt" => m |= MOD_ALT,
            "ctrl" | "control" => m |= MOD_CONTROL,
            "shift" => m |= MOD_SHIFT,
            "win" => m |= MOD_WIN,
            "space" => key = Some(VK_SPACE.0 as u32),
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
                key = Some(k.as_bytes()[0].to_ascii_uppercase() as u32)
            }
            k => key = k.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()).filter(|n| (1..=24).contains(n)).map(|n| 0x6F + n),
        }
    }
    key.map(|k| (m, k))
}

fn set_hotkeys(hwnd: HWND, app: &mut App) {
    let want = app.cfg.get("search_hotkey").unwrap_or("Alt+Space").to_owned();
    let ok = |id: i32, s: &str| {
        parse_hotkey(s).is_some_and(|(m, k)| unsafe { RegisterHotKey(Some(hwnd), id, m, k) }.is_ok())
    };
    // Another launcher may own the first choice. Take the next and say so.
    match [want.as_str(), "Ctrl+Alt+Space", "Ctrl+Shift+Space"].into_iter().find(|s| ok(1, s)) {
        Some(s) => {
            app.hotkey = s.to_owned();
            if s != want {
                let t = format!("{want} is taken. Search is on {s}");
                app.flash(app::Hud::Note(icons::SEARCH, t, gfx::WHITE), 5000);
            }
        }
        None => app.hotkey = lang::tr("the tray icon").into(),
    }
    let mic = app.cfg.get("mic_hotkey").unwrap_or("Ctrl+Alt+M").to_owned();
    ok(2, &mic);
    // These have no default, so they never take a shortcut nobody asked for.
    for (id, k) in [(3, "island_hotkey"), (4, "play_hotkey"), (5, "quiet_hotkey")] {
        if let Some(s) = app.cfg.get(k) {
            ok(id, s);
        }
    }
}

fn log_panics() {
    std::panic::set_hook(Box::new(|i| {
        let _ = std::fs::write(sys::data_dir().join("crash.txt"), format!("Winland {}\r\n{i}\r\n", env!("CARGO_PKG_VERSION")));
    }));
}

fn main() {
    log_panics();
    #[cfg(feature = "preview")]
    if let Some(dir) = std::env::args().nth(1) {
        return preview::run(&dir);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a.starts_with("--")) {
        // Commands talk to a running island and never start one.
        std::process::exit(if tell(&args) { 0 } else { 1 });
    }
    if let Err(e) = run() {
        let _ = std::fs::write(sys::data_dir().join("crash.txt"), format!("{e}"));
    }
}

fn run() -> windows::core::Result<()> {
    unsafe {
        let _one = CreateMutexW(None, true, w!("Local\\WinlandIsland"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(h) = FindWindowW(CLASS, None) {
                let _ = PostMessageW(Some(h), WM_AGAIN, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
        let inst = GetModuleHandleW(None)?;
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&wc);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(glass_proc), lpszClassName: CLASS_GLASS, ..wc });
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            CLASS,
            w!("Winland"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(inst.into()),
            None,
        )?;

        let (tx, rx) = std::sync::mpsc::channel();
        event::init(tx, hwnd);
        let cfg = sys::Config::load();
        lang::init(cfg.get("lang"));
        let link = discord::start(|c| sys::save_tokens(&c.token, &c.refresh));
        if let (Some(id), Some(secret)) = (cfg.get("discord_id"), cfg.secret("discord_secret")) {
            let (token, refresh) = sys::tokens().unwrap_or_default();
            let creds = discord::Creds { id: id.into(), secret, token, refresh };
            link.send(discord::Cmd::Connect { creds, ask: false });
        }
        let mut place = Place::find(&cfg);
        let mut app = App::new(cfg, media::start(), link)?;
        app.hwnd = hwnd;
        app.calm = calm();
        app.transparency = transparency();
        app.set_look();
        app.system_accent = system_accent();
        app.accent = app.system_accent;
        app.audio = audio::Audio::new().ok();
        if let Some(a) = &app.audio {
            (app.vol, app.vol_muted) = a.volume();
            app.mic_muted = a.mic_muted();
        }
        app.power();
        app.text.set_scale(place.scale);
        privacy::start();
        shelf::accept(hwnd);
        set_hotkeys(hwnd, &mut app);
        let icon = tray_icon();
        tray(hwnd, true, icon);
        app.indexed = index::exists();
        let mut first_index = (!app.indexed).then(|| Instant::now() + Duration::from_secs(4));

        let mut surf = surface::Surface::new();
        let mut glass: Option<Backdrop> = None;
        let mut watch = Watcher::new();
        put(In::Foreground);
        let mut before = HWND::default();
        let mut shown = false;
        let mut hidden = false;
        let mut settled = false;
        let mut last = Instant::now();
        // When the last animation frame went out.
        let mut flushed = Instant::now();
        // Window size during the current motion.
        let mut room = (0, 0);
        // Where the pointer last was on the screen.
        let mut pointer = POINT::default();
        let mut grab: Option<(i32, i32, f32, bool)> = None;
        let mut high = 0u16;
        let mut nudged = Instant::now();

        'main: loop {
            // Sleep until a message or the next planned moment.
            let now = Instant::now();
            let moving = app.moving() && !hidden;
            if !moving && !app.dirty && !app.bars_only {
                let until = if hidden { app.timer.as_ref().filter(|t| t.paused.is_none()).map(|t| t.end) } else { app.next_wake(now) };
                let until = [until, first_index].into_iter().flatten().min();
                let ms = until.map_or(INFINITE, |t| t.saturating_duration_since(now).as_millis() as u32 + 1);
                MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'main;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            event::begin_drain();
            while let Ok(e) = rx.try_recv() {
                app.event(e);
            }
            while let Some(i) = QUEUE.with(|q| q.borrow_mut().pop_front()) {
                match i {
                    In::Move(x, y) => {
                        if let Some((gx, gy, _, on)) = grab {
                            let mut p = POINT::default();
                            let _ = GetCursorPos(&mut p);
                            if !on && (p.x - gx).abs().max((p.y - gy).abs()) as f32 > 6.0 * place.scale {
                                if app.drag_started() {
                                    grab = None;
                                    let _ = ReleaseCapture();
                                } else if app.view == View::Compact {
                                    grab = Some((gx, gy, place.at, true));
                                    app.cancel_press();
                                }
                            }
                            if let Some((gx, _, at, true)) = grab {
                                let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
                                let w = (place.rect.right - place.rect.left) as f32;
                                let cx = place.rect.left as f32 + w * at + (p.x - gx) as f32;
                                if m != place.mon {
                                    place = Place::on(m, 0.5);
                                    app.text.set_scale(place.scale);
                                    grab = Some((p.x, p.y, 0.5, true));
                                } else {
                                    let half = (app.w.to / 2.0 + 12.0) * place.scale;
                                    let l = place.rect.left as f32;
                                    let mut a = (cx.clamp(l + half, l + w - half) - l) / w;
                                    // A soft notch in the middle.
                                    if (a - 0.5).abs() * w < 26.0 * place.scale {
                                        a = 0.5;
                                    }
                                    place.at = a;
                                }
                                app.dirty = true;
                                continue;
                            }
                        }
                        if !app.inside {
                            let mut t = TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                dwHoverTime: 0,
                            };
                            let _ = TrackMouseEvent(&mut t);
                        }
                        let mut p = POINT::default();
                        let _ = GetCursorPos(&mut p);
                        app.mouse_move(x as f32, y as f32, std::mem::replace(&mut pointer, p) != p);
                    }
                    In::Leave => app.mouse_leave(),
                    In::Down(x, y) => {
                        let mut p = POINT::default();
                        let _ = GetCursorPos(&mut p);
                        SetCapture(hwnd);
                        app.mouse_down(x as f32, y as f32);
                        if app.view == View::Link {
                            // Clicks never take the focus, except where there is something to type.
                            app.wants.focus = Some(true);
                        }
                        grab = Some((p.x, p.y, place.at, false));
                    }
                    In::Up(x, y) => {
                        let _ = ReleaseCapture();
                        if matches!(grab.take(), Some((.., true))) {
                            app.cfg.set("position", place.at);
                            app.cfg.set("monitor", Place::name(place.mon));
                            put(In::Foreground);
                        } else {
                            app.mouse_up(x as f32, y as f32);
                        }
                    }
                    In::Menu => app.show(View::Settings),
                    In::Wheel(d) => app.wheel(d),
                    In::Char(c) => {
                        if (0xD800..0xDC00).contains(&c) {
                            high = c;
                        } else {
                            let pair = [std::mem::take(&mut high), c];
                            let s = if pair[0] != 0 { &pair[..] } else { &pair[1..] };
                            if let Some(Ok(c)) = char::decode_utf16(s.iter().copied()).next() {
                                app.typed(c);
                            }
                        }
                    }
                    In::Key(k, ctrl, shift) => app.key(k, ctrl, shift),
                    In::Hotkey(id) => {
                        if hidden && id == 1 {
                            hidden = false;
                        }
                        app.hotkey(id);
                    }
                    In::Inactive => {
                        // A late notice from before the bar took the focus must not close it.
                        if app.view == View::Search && GetForegroundWindow() != hwnd {
                            app.show(View::Compact);
                            app.wants.focus = None;
                        }
                    }
                    In::Foreground => {
                        let f = GetForegroundWindow();
                        watch.follow(f);
                        if f != hwnd {
                            let o = what_covers(f, hwnd, place.mon);
                            let covered = o == Over::Maximized && app.cfg.on("tuck", true);
                            if covered != app.covered {
                                app.covered = covered;
                                app.dirty = true;
                            }
                            // Programs the user listed, such as a screen recorder.
                            let listed = app.cfg.get("hide_over").is_some_and(|l| {
                                sys::window_exe(f).is_some_and(|e| l.split(',').any(|n| n.trim().eq_ignore_ascii_case(&e)))
                            });
                            let hide = o == Over::FullScreen || listed;
                            if hide != hidden {
                                hidden = hide;
                                app.dirty = true;
                                if hide {
                                    app.show(View::Compact);
                                    app.wants.focus = None;
                                }
                            }
                            if app.view == View::Settings && !app.inside {
                                app.show(View::Compact);
                            }
                            if nudged.elapsed() > Duration::from_secs(8) {
                                nudged = Instant::now();
                                app.nudge_discord();
                            }
                        }
                    }
                    In::Screen => {
                        place = Place::find(&app.cfg);
                        app.text.set_scale(place.scale);
                        put(In::Foreground);
                        app.dirty = true;
                    }
                    In::Theme => {
                        let old = std::mem::replace(&mut app.system_accent, system_accent());
                        if app.accent == old {
                            app.accent = app.system_accent;
                        }
                        app.calm = calm();
                        app.transparency = transparency();
                        app.set_look();
                        app.dirty = true;
                    }
                    In::Power => app.power(),
                    In::Tray(WM_LBUTTONUP) => app.show(View::Panel),
                    In::Tray(WM_RBUTTONUP) => match tray_menu(hwnd) {
                        1 => app.show(View::Panel),
                        2 => app.show(View::Search),
                        3 => app.show(View::Settings),
                        4 => break 'main,
                        _ => {}
                    },
                    In::Tray(_) => {}
                    In::Shell => tray(hwnd, true, icon),
                    In::Told(s) => app.told(&s),
                    In::Again => app.show(View::Panel),
                }
            }

            let now = Instant::now();
            app.tick(now);
            if first_index.is_some_and(|t| now >= t) {
                first_index = None;
                search::rebuild();
            }
            let wants = std::mem::take(&mut app.wants);
            if wants.quit {
                break;
            }
            match wants.focus {
                Some(true) => {
                    let f = GetForegroundWindow();
                    if f != hwnd {
                        before = f;
                    }
                    let _ = SetForegroundWindow(hwnd);
                    let _ = SetFocus(Some(hwnd));
                }
                Some(false) if GetForegroundWindow() == hwnd && !before.is_invalid() => {
                    let _ = SetForegroundWindow(before);
                }
                _ => {}
            }
            if let Some(h) = wants.switch_to {
                let h = HWND(h as *mut _);
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
            }
            if let Some(files) = wants.drag_out {
                if shelf::drag_out(hwnd, &files) {
                    app.shelf.retain(|s| !files.contains(&s.0));
                }
                app.dirty = true;
            }

            if hidden {
                app.dirty = false;
                if shown {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    shown = false;
                    surf.trim(0, 0);
                    glass = None;
                }
                continue;
            }
            let bars = std::mem::take(&mut app.bars_only);
            if bars && !app.dirty && !moving {
                // The level meter repaints a patch the size of a fingernail.
                if let Some(r) = app.bars_rect {
                    let s = place.scale;
                    let (cw, ch, body) = app.bounds(s);
                    let (x, y) = corner(&place, &app, body);
                    let only = RECT {
                        left: r.x.floor() as i32,
                        top: r.y.floor() as i32,
                        right: (r.x + r.w).ceil() as i32,
                        bottom: (r.y + r.h).ceil() as i32,
                    };
                    surf.paint(hwnd, x, y, cw, ch, s, Some(only), |c| app.draw(c, body));
                }
            }
            if app.dirty || moving {
                app.retarget();
                let now = Instant::now();
                // After a sleep the clock starts fresh, so motion never jumps.
                let dt = if moving { (now - last).as_secs_f32().min(0.05) } else { 1.0 / 120.0 };
                last = now;
                let m = app.step(dt);
                app.dirty = false;
                let s = place.scale;
                let (mut cw, mut ch, body) = app.bounds(s);
                let go_on = m || app.moving();
                if go_on && glass.is_some() {
                    // A window that changes size reaches the screen late, and the blur would be out of
                    // step. So it keeps the largest size it needs until the shape is as good as there.
                    let (tw, th) = app.room(s);
                    if (cw - tw).abs() <= 2 && (ch - th).abs() <= 2 {
                        room = (0, 0);
                    }
                    room = (room.0.max(cw).max(tw), room.1.max(ch).max(th));
                    (cw, ch) = room;
                } else {
                    room = (0, 0);
                }
                let (x, y) = corner(&place, &app, body);
                surf.paint(hwnd, x, y, cw, ch, s, None, |c| {
                    app.draw(c, body);
                    if let Some(g) = &mut glass {
                        g.place(hwnd, x, y, body, app.r.v * s, app.drop_at, s, false);
                    }
                });
                if app.look == gfx::Look::Black {
                    glass = None;
                } else {
                    if glass.is_none() {
                        glass = Backdrop::new(CLASS_GLASS);
                        if glass.is_none() {
                            // No blur here, and clear glass would be hard to read.
                            app.transparency = false;
                            app.set_look();
                        }
                    }
                    if let Some(g) = &mut glass {
                        g.place(hwnd, x, y, body, app.r.v * s, app.drop_at, s, true);
                    }
                }
                if !shown {
                    shown = true;
                    let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                }
                if go_on {
                    settled = false;
                    // One frame per screen refresh, or every second one on screens so fast
                    // (above 200 Hz) that drawing them all costs twice for no visible gain.
                    let mut quick = 0;
                    loop {
                        let t = Instant::now();
                        let _ = DwmFlush();
                        if t.elapsed() < Duration::from_micros(100) {
                            quick += 1;
                            if quick == 2 {
                                // The compositor is not pacing us, a remote session for example.
                                std::thread::sleep(Duration::from_millis(7));
                                break;
                            }
                        } else if flushed.elapsed() >= Duration::from_millis(5) {
                            break;
                        }
                    }
                    flushed = Instant::now();
                } else if !settled {
                    settled = true;
                    app.trim();
                    surf.trim(cw, ch);
                    if let Some(g) = &glass {
                        g.settle(hwnd);
                    }
                }
            }
        }
        search::quit();
        tray(hwnd, false, icon);
        let _ = DestroyIcon(icon);
        let _ = CoFreeUnusedLibraries();
        // Every COM registration is process local, Windows drops it with the process.
        ExitProcess(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkeys() {
        assert_eq!(parse_hotkey("Alt+Space"), Some((MOD_NOREPEAT | MOD_ALT, 32)));
        assert_eq!(parse_hotkey("ctrl + alt + m"), Some((MOD_NOREPEAT | MOD_ALT | MOD_CONTROL, 77)));
        assert_eq!(parse_hotkey("win+f4"), Some((MOD_NOREPEAT | MOD_WIN, 0x73)));
        assert_eq!(parse_hotkey("alt+"), None);
    }
}
