//! Small Win32 helpers: registry, settings file, secrets, HTTPS, pictures, clipboard.

use crate::gfx::Image;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, Interface, PCWSTR, PWSTR, Result, w};

pub fn wide(s: &str) -> HSTRING {
    HSTRING::from(s)
}

/// Copies a string allocated by COM and frees it.
pub fn take_pwstr(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}

pub fn data_dir() -> PathBuf {
    // Tests must never touch the real settings or index.
    if cfg!(test) {
        let d = std::env::temp_dir().join(format!("winland-data-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&d);
        return d;
    }
    let base = unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None) }
        .map(|p| PathBuf::from(take_pwstr(p)))
        .unwrap_or_else(|_| std::env::temp_dir());
    let d = base.join("Winland");
    let _ = std::fs::create_dir_all(&d);
    d
}

// ---- settings ----------------------------------------------------------------

/// Plain `key = value` file in %LOCALAPPDATA%\Winland\settings.txt.
#[derive(Default)]
pub struct Config {
    map: BTreeMap<String, String>,
    path: PathBuf,
}

impl Config {
    pub fn load() -> Config {
        let path = data_dir().join("settings.txt");
        let mut map = BTreeMap::new();
        for l in std::fs::read_to_string(&path).unwrap_or_default().lines() {
            if let Some((k, v)) = l.split_once('=') {
                if !k.trim_start().starts_with('#') {
                    map.insert(k.trim().to_owned(), v.trim().to_owned());
                }
            }
        }
        Config { map, path }
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.map.get(k).map(|s| s.as_str())
    }
    pub fn on(&self, k: &str, default: bool) -> bool {
        self.get(k).map_or(default, |v| v == "on")
    }
    pub fn num(&self, k: &str, default: f32) -> f32 {
        self.get(k).and_then(|v| v.parse().ok()).unwrap_or(default)
    }
    pub fn set(&mut self, k: &str, v: impl ToString) {
        self.map.insert(k.into(), v.to_string());
        self.save();
    }
    pub fn unset(&mut self, k: &str) {
        self.map.remove(k);
        self.save();
    }
    fn save(&self) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        let s: String = self.map.iter().map(|(k, v)| format!("{k} = {v}\r\n")).collect();
        // Write next to it, then swap, so a crash can never leave half a file.
        let tmp = self.path.with_extension("tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }
    /// Stores a value encrypted for this Windows account.
    pub fn set_secret(&mut self, k: &str, v: &str) {
        if let Some(b) = dpapi(v.as_bytes(), true) {
            self.set(k, b.iter().map(|b| format!("{b:02x}")).collect::<String>());
        }
    }
    pub fn secret(&self, k: &str) -> Option<String> {
        let h = self.get(k)?;
        let b: Option<Vec<u8>> =
            h.as_bytes().chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect();
        String::from_utf8(dpapi(&b?, false)?).ok()
    }
}

/// Discord login tokens, kept apart from the settings and encrypted the same way.
pub fn save_tokens(token: &str, refresh: &str) {
    if let Some(b) = dpapi(format!("{token}\n{refresh}").as_bytes(), true) {
        let _ = std::fs::write(data_dir().join("discord.txt"), b);
    }
}

pub fn tokens() -> Option<(String, String)> {
    let b = std::fs::read(data_dir().join("discord.txt")).ok()?;
    let s = String::from_utf8(dpapi(&b, false)?).ok()?;
    s.split_once('\n').map(|(a, b)| (a.to_owned(), b.to_owned()))
}

fn dpapi(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    unsafe {
        let i = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut o = CRYPT_INTEGER_BLOB::default();
        if seal {
            CryptProtectData(&i, PCWSTR::null(), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o).ok()?;
        } else {
            CryptUnprotectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o).ok()?;
        }
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(o.pbData as _)));
        Some(v)
    }
}

// ---- registry ----------------------------------------------------------------

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");

pub fn autostart() -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, RUN, w!("Winland"), RRF_RT_REG_SZ, None, None, None).is_ok() }
}

pub fn set_autostart(on: bool) {
    unsafe {
        let mut k = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, RUN, None, KEY_SET_VALUE, &mut k).is_err() {
            return;
        }
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let v: Vec<u8> =
                    format!("\"{}\"\0", exe.display()).encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
                let _ = RegSetValueExW(k, w!("Winland"), None, REG_SZ, Some(&v));
            }
        } else {
            let _ = RegDeleteValueW(k, w!("Winland"));
        }
        let _ = RegCloseKey(k);
    }
}

pub fn reg_u32(key: &str, val: &str) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &wide(key),
            &wide(val),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut v as *mut _ as _),
            Some(&mut n),
        )
        .is_ok()
        .then_some(v)
    }
}

// ---- HTTPS -------------------------------------------------------------------

struct Net(*mut core::ffi::c_void);
impl Drop for Net {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

/// One blocking HTTPS request. Only ever called from worker threads.
pub fn https(method: &str, host: &str, path: &str, form: Option<&str>) -> Option<(u32, Vec<u8>)> {
    unsafe {
        let s = Net(WinHttpOpen(
            w!("Winland/0.1"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ));
        if s.0.is_null() {
            return None;
        }
        let _ = WinHttpSetTimeouts(s.0, 8000, 8000, 10000, 15000);
        let c = Net(WinHttpConnect(s.0, &wide(host), 443, 0));
        if c.0.is_null() {
            return None;
        }
        let r = Net(WinHttpOpenRequest(
            c.0,
            &wide(method),
            &wide(path),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if r.0.is_null() {
            return None;
        }
        let head: Vec<u16> = "Content-Type: application/x-www-form-urlencoded".encode_utf16().collect();
        let body = form.unwrap_or("").as_bytes();
        WinHttpSendRequest(
            r.0,
            form.map(|_| &head[..]),
            form.map(|_| body.as_ptr() as *const _),
            body.len() as u32,
            body.len() as u32,
            0,
        )
        .ok()?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).ok()?;
        let (mut code, mut n) = (0u32, 4u32);
        WinHttpQueryHeaders(
            r.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut code as *mut _ as _),
            &mut n,
            std::ptr::null_mut(),
        )
        .ok()?;
        let mut out = vec![];
        let mut buf = vec![0u8; 16384];
        loop {
            let mut got = 0;
            WinHttpReadData(r.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut got).ok()?;
            if got == 0 || out.len() > 4 << 20 {
                return Some((code, out));
            }
            out.extend_from_slice(&buf[..got as usize]);
        }
    }
}

/// Fahrenheit where Windows is set to US measurements, Celsius elsewhere.
pub fn fahrenheit() -> bool {
    use windows::Win32::Globalization::*;
    let mut b = [0u16; 4];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IMEASURE, Some(&mut b)) };
    n > 0 && b[0] == b'1' as u16
}

/// Program name of a window, such as "game.exe".
pub fn window_exe(h: HWND) -> Option<String> {
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 1024], 1024);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n);
        let _ = CloseHandle(p);
        ok.ok()?;
        String::from_utf16_lossy(&b[..n as usize]).rsplit('\\').next().map(|s| s.to_owned())
    }
}

/// Bytes received and sent by all network cards since they came up.
pub fn traffic() -> Option<(u64, u64)> {
    use windows::Win32::NetworkManagement::IpHelper::*;
    use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
    unsafe {
        let mut t = std::ptr::null_mut();
        GetIfTable2(&mut t).ok().ok()?;
        let rows = std::slice::from_raw_parts(std::ptr::addr_of!((*t).Table) as *const MIB_IF_ROW2, (*t).NumEntries as usize);
        let sum = rows
            .iter()
            // Real cards only, or a VPN and the filters on top would count twice.
            .filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 1 == 1 && r.OperStatus == IfOperStatusUp)
            .fold((0, 0), |a, r| (a.0 + r.InOctets, a.1 + r.OutOctets));
        FreeMibTable(t as _);
        Some(sum)
    }
}

pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

// ---- pictures ----------------------------------------------------------------

/// Decodes any picture format Windows knows, scaled down to fit `max` pixels.
pub fn decode(stream: &IStream, max: u32) -> Result<Image> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let d = f.CreateDecoderFromStream(stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = d.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        if w == 0 || h == 0 || w > 16384 || h > 16384 {
            return Err(E_INVALIDARG.into());
        }
        let k = (max as f32 / w.min(h) as f32).min(1.0);
        let (sw, sh) = (((w as f32 * k) as u32).clamp(1, max * 4), ((h as f32 * k) as u32).clamp(1, max * 4));
        let scaler = f.CreateBitmapScaler()?;
        scaler.Initialize(&frame, sw, sh, WICBitmapInterpolationModeFant)?;
        let c = f.CreateFormatConverter()?;
        c.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let mut px = vec![0u32; (sw * sh) as usize];
        c.CopyPixels(
            std::ptr::null(),
            sw * 4,
            std::slice::from_raw_parts_mut(px.as_mut_ptr() as *mut u8, px.len() * 4),
        )?;
        Ok(Image { w: sw as i32, h: sh as i32, px })
    }
}

pub fn decode_bytes(b: &[u8], max: u32) -> Option<Image> {
    let s = unsafe { SHCreateMemStream(Some(b)) }?;
    decode(&s, max).ok()
}

/// Icon of a file or app as Explorer shows it.
pub fn shell_icon(path: &str, size: i32) -> Option<Image> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&wide(path), None).ok()?;
        let f: IShellItemImageFactory = item.cast().ok()?;
        let bmp = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let img = bitmap(bmp);
        let _ = DeleteObject(bmp.into());
        img
    }
}

unsafe fn bitmap(b: HBITMAP) -> Option<Image> {
    unsafe {
        let mut info = BITMAP::default();
        if GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut info as *mut _ as _)) == 0 {
            return None;
        }
        let (w, h) = (info.bmWidth, info.bmHeight.abs());
        if w <= 0 || h <= 0 || w > 1024 || h > 1024 {
            return None;
        }
        let mut bi = BITMAPINFO {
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
        let mut px = vec![0u32; (w * h) as usize];
        let dc = GetDC(None);
        let n = GetDIBits(dc, b, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, dc);
        if n == 0 {
            return None;
        }
        if px.iter().all(|p| p & 0xFFFFFF == 0) {
            // Nothing in it: better the drawn icon than a black square.
            return None;
        }
        if px.iter().all(|p| p >> 24 == 0) {
            px.iter_mut().for_each(|p| *p |= 0xFF000000);
        } else {
            // Shell bitmaps are premultiplied, undo that.
            for p in &mut px {
                let a = *p >> 24;
                if a != 0 && a != 255 {
                    let f = |v: u32| ((v & 255) * 255 / a).min(255);
                    *p = a << 24 | f(*p >> 16) << 16 | f(*p >> 8) << 8 | f(*p);
                }
            }
        }
        Some(Image { w, h, px })
    }
}

// ---- clipboard ---------------------------------------------------------------

pub fn clip_text(owner: HWND) -> Option<String> {
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let r = (|| {
            let h = GetClipboardData(13).ok()?; // CF_UNICODETEXT
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let max = (GlobalSize(g) / 2).min(4096);
            let s = std::slice::from_raw_parts(p, max);
            let end = s.iter().position(|c| *c == 0).unwrap_or(max);
            let t = String::from_utf16_lossy(&s[..end]);
            let _ = GlobalUnlock(g);
            Some(t)
        })();
        let _ = CloseClipboard();
        r
    }
}

pub fn set_clip_text(owner: HWND, s: &str) {
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let u: Vec<u16> = s.encode_utf16().chain([0]).collect();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
                let _ = GlobalUnlock(g);
                // The clipboard owns the memory only when this succeeds.
                if SetClipboardData(13, Some(HANDLE(g.0))).is_err() {
                    let _ = GlobalFree(Some(g));
                }
            }
        }
        let _ = CloseClipboard();
    }
}

// ---- launching ---------------------------------------------------------------

pub fn open(target: &str, args: &str, admin: bool) {
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let dir = Path::new(target).parent().map(|p| p.display().to_string()).unwrap_or_default();
    let (file, args, dir) = (wide(target), wide(args), wide(&dir));
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // The calling thread ends right after this, so nothing may be left pending.
        fMask: SEE_MASK_NOASYNC,
        lpVerb: if admin { w!("runas") } else { PCWSTR::null() },
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        lpDirectory: if target.get(1..3) == Some(":\\") { PCWSTR(dir.as_ptr()) } else { PCWSTR::null() },
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        let _ = ShellExecuteExW(&mut i);
    }
}

pub fn reveal(path: &str) {
    unsafe {
        let pidl = ILCreateFromPathW(&wide(path));
        if !pidl.is_null() {
            let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
            ILFree(Some(pidl));
        }
    }
}
