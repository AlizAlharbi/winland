//! Which app is using the microphone or camera. Windows records this in the
//! registry for its own privacy page, and the registry can notify us, so this
//! costs nothing while nothing changes.

use crate::event::{Capture, Ev, post};
use windows::Win32::Foundation::{CloseHandle, FILETIME, WAIT_FAILED};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForMultipleObjects};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

const BASE: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\";

pub fn start() {
    let _ = std::thread::Builder::new().name("privacy".into()).stack_size(128 << 10).spawn(run);
}

fn run() {
    unsafe {
        let mut keys = vec![];
        let mut evs = vec![];
        for kind in ["microphone", "webcam"] {
            let mut k = HKEY::default();
            let path = HSTRING::from(format!("{BASE}{kind}"));
            if RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_READ | KEY_NOTIFY, &mut k).is_ok() {
                if let Ok(e) = CreateEventW(None, false, false, PCWSTR::null()) {
                    keys.push((k, kind == "webcam"));
                    evs.push(e);
                }
            }
        }
        if keys.is_empty() {
            return;
        }
        let flags = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
        let mut last = vec![];
        for (k, e) in keys.iter().zip(&evs) {
            let _ = RegNotifyChangeKeyValue(k.0, true, flags, Some(*e), true);
        }
        loop {
            let mut now = vec![];
            for (k, cam) in &keys {
                scan(*k, *cam, &mut now);
            }
            let same = |a: &Vec<Capture>, b: &Vec<Capture>| {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.app == b.app && a.camera == b.camera)
            };
            if !same(&now, &last) {
                post(Ev::Captures(now.clone()));
                last = now;
            }
            let r = WaitForMultipleObjects(&evs, false, INFINITE);
            if r == WAIT_FAILED {
                return;
            }
            // Re-arm before reading so no change can slip through.
            let i = r.0 as usize;
            if i >= keys.len() || RegNotifyChangeKeyValue(keys[i].0, true, flags, Some(evs[i]), true).is_err() {
                return;
            }
        }
    }
}

unsafe fn scan(root: HKEY, camera: bool, out: &mut Vec<Capture>) {
    unsafe {
        each_key(root, |name, k| {
            if name == "NonPackaged" {
                each_key(k, |exe, k| {
                    let file = exe.rsplit('#').next().unwrap_or(&exe).to_owned();
                    if let Some(age) = active(k) {
                        // An app that crashed can leave its entry open forever.
                        if running(&file) {
                            let app = file.strip_suffix(".exe").unwrap_or(&file).to_owned();
                            out.push(Capture { app, camera, age });
                        }
                    }
                });
            } else if let Some(age) = active(k) {
                // Packaged: "Publisher.Name_hash"
                let app = name.split('_').next().unwrap_or(&name).rsplit('.').next().unwrap_or(&name).to_owned();
                out.push(Capture { app, camera, age });
            }
        });
    }
}

unsafe fn each_key(root: HKEY, mut f: impl FnMut(String, HKEY)) {
    unsafe {
        for i in 0.. {
            let mut buf = [0u16; 256];
            let mut n = buf.len() as u32;
            if RegEnumKeyExW(root, i, Some(PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None).is_err() {
                break;
            }
            let mut k = HKEY::default();
            if RegOpenKeyExW(root, PCWSTR(buf.as_ptr()), None, KEY_READ, &mut k).is_ok() {
                f(String::from_utf16_lossy(&buf[..n as usize]), k);
                let _ = RegCloseKey(k);
            }
        }
    }
}

/// Seconds since this app started capturing, or None when it is not.
unsafe fn active(k: HKEY) -> Option<u64> {
    let get = |v: PCWSTR| {
        let (mut x, mut n) = (0u64, 8u32);
        unsafe {
            RegGetValueW(k, PCWSTR::null(), v, RRF_RT_REG_QWORD, None, Some(&mut x as *mut _ as _), Some(&mut n))
                .is_ok()
                .then_some(x)
        }
    };
    let (start, stop) = (get(w!("LastUsedTimeStart"))?, get(w!("LastUsedTimeStop"))?);
    if start == 0 || stop != 0 {
        return None;
    }
    let f: FILETIME = unsafe { GetSystemTimeAsFileTime() };
    let now = (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    Some(now.saturating_sub(start) / 10_000_000)
}

fn running(exe: &str) -> bool {
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return true };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(s, &mut p).is_ok();
        let mut hit = false;
        while ok && !hit {
            let n = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            hit = String::from_utf16_lossy(&p.szExeFile[..n]).eq_ignore_ascii_case(exe);
            ok = Process32NextW(s, &mut p).is_ok();
        }
        let _ = CloseHandle(s);
        hit
    }
}
