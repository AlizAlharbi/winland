//! The search bar's brain: apps, open windows, files, settings, commands, maths.
//!
//! A worker thread exists only while the bar is open. It maps the file index,
//! answers queries, loads icons, and then goes away with everything it allocated.

use crate::event::{Ev, post};
use crate::lang::{in_arabic, tr, trf};
use crate::index::{self, Index, folded};
use crate::{calc, sys};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

pub const ROWS: usize = 7;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    App,
    Window,
    File,
    Folder,
    Setting,
    Command,
    Calc,
    Timer,
    Web,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub kind: Kind,
    pub title: String,
    pub sub: String,
    /// What opens: a path, an app id, a URI, a command name, a window handle.
    pub target: String,
    pub score: i32,
}

impl Hit {
    fn new(kind: Kind, title: &str, sub: &str, target: &str, score: i32) -> Hit {
        Hit { kind, title: title.into(), sub: sub.into(), target: target.into(), score }
    }
    /// Shell path to take the icon from.
    pub fn icon_path(&self) -> Option<String> {
        match self.kind {
            Kind::App => Some(format!("shell:AppsFolder\\{}", self.target)),
            Kind::File | Kind::Folder => Some(self.target.clone()),
            _ => None,
        }
    }
}

const SETTINGS: &[(&str, &str, &str)] = &[
    ("Display", "resolution scale brightness hdr monitor screen refresh rate", "display"),
    ("Night light", "blue light warm screen", "nightlight"),
    ("Sound", "audio volume speaker microphone output input", "sound"),
    ("Volume mixer", "app volume sound audio", "apps-volume"),
    ("Notifications", "alerts do not disturb", "notifications"),
    ("Power and battery", "sleep energy saver screen off", "powersleep"),
    ("Storage", "disk space cleanup drive", "storagesense"),
    ("Multitasking", "snap windows virtual desktops", "multitasking"),
    ("Clipboard", "copy history paste", "clipboard"),
    ("Remote Desktop", "rdp", "remotedesktop"),
    ("About this PC", "specs ram processor device name windows version system info", "about"),
    ("Bluetooth", "devices headphones pair", "bluetooth"),
    ("Printers and scanners", "print", "printers"),
    ("Mouse", "pointer speed cursor", "mousetouchpad"),
    ("Touchpad", "gestures", "devices-touchpad"),
    ("Keyboard typing", "autocorrect", "typing"),
    ("Wi-Fi", "wireless internet network", "network-wifi"),
    ("Network status", "internet connection ip", "network-status"),
    ("VPN", "private network", "network-vpn"),
    ("Mobile hotspot", "tethering share internet", "network-mobilehotspot"),
    ("Airplane mode", "radio", "network-airplanemode"),
    ("Proxy", "network", "network-proxy"),
    ("Wallpaper", "background desktop picture", "personalization-background"),
    ("Colors", "dark mode light theme accent", "colors"),
    ("Themes", "dark mode personalize", "themes"),
    ("Lock screen", "", "lockscreen"),
    ("Taskbar", "icons alignment", "taskbar"),
    ("Start menu", "", "personalization-start"),
    ("Fonts", "typeface", "fonts"),
    ("Installed apps", "uninstall remove programs features", "appsfeatures"),
    ("Default apps", "browser file type", "defaultapps"),
    ("Startup apps", "boot launch login", "startupapps"),
    ("Accounts", "your info profile picture", "yourinfo"),
    ("Sign-in options", "pin password fingerprint hello face", "signinoptions"),
    ("Date and time", "clock time zone", "dateandtime"),
    ("Language and region", "keyboard layout arabic english input", "regionlanguage"),
    ("Game Mode", "gaming performance", "gaming-gamemode"),
    ("Game Bar", "xbox capture record", "gaming-gamebar"),
    ("Text size", "accessibility bigger", "easeofaccess-display"),
    ("Mouse pointer size", "cursor accessibility", "easeofaccess-mousepointer"),
    ("Windows Security", "virus defender firewall antivirus", "windowsdefender"),
    ("Microphone privacy", "permission", "privacy-microphone"),
    ("Camera privacy", "permission webcam", "privacy-webcam"),
    ("Location privacy", "gps permission", "privacy-location"),
    ("Windows Update", "updates upgrade version", "windowsupdate"),
    ("Recovery", "reset pc", "recovery"),
    ("Troubleshoot", "fix problems", "troubleshoot"),
    ("For developers", "developer mode", "developers"),
];

/// (title, keywords, id). Ids starting with `!` need a second Enter.
const COMMANDS: &[(&str, &str, &str)] = &[
    ("Lock", "lock screen pc", "lock"),
    ("Sleep", "suspend standby", "!sleep"),
    ("Restart", "reboot", "!restart"),
    ("Shut down", "shutdown power off turn off", "!shutdown"),
    ("Sign out", "log off logout", "!signout"),
    ("Empty Recycle Bin", "trash delete clean", "!bin"),
    ("Mute microphone", "mic unmute", "mic"),
    ("Mute sound", "volume unmute silence", "mute"),
    ("Keep awake", "caffeine no sleep", "awake"),
    ("Quiet mode", "do not disturb dnd focus silence messages", "quiet"),
    ("Winland settings", "options preferences island", "settings"),
];

#[cfg(test)]
pub fn titles() -> impl Iterator<Item = &'static str> {
    SETTINGS.iter().chain(COMMANDS).map(|s| s.0)
}

/// How well `q` matches a name, both folded. 0 means not at all.
pub fn fuzzy(q: &str, name: &str) -> i32 {
    let len = name.chars().count() as i32;
    if q.is_empty() {
        return 0;
    }
    if name == q {
        return 1000;
    }
    if name.starts_with(q) {
        return 900 - len.min(60);
    }
    if let Some(i) = name.find(q) {
        let word = !name[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric());
        return if word { 820 } else { 640 } - len.min(60);
    }
    // Initials: "vsc" finds Visual Studio Code.
    let plain: String = q.chars().filter(|c| *c != ' ').collect();
    let initials: String =
        name.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect();
    if plain.len() > 1 && initials.starts_with(&plain) {
        return 780 - len.min(60);
    }
    // Every word of the query somewhere, in any order.
    let mut words = q.split_whitespace().peekable();
    if q.contains(' ') && words.peek().is_some() && words.all(|w| name.contains(w)) {
        return 700 - len.min(60);
    }
    if plain.chars().count() >= 3 {
        // Letters in order, starting at the first letter of a word.
        let mut it = plain.chars();
        let mut want = it.next();
        let (mut runs, mut prev, mut boundary) = (0, false, true);
        for c in name.chars() {
            let hit = Some(c) == want && (want != plain.chars().next() || runs > 0 || boundary);
            if hit {
                runs += !prev as i32;
                want = it.next();
            }
            prev = hit;
            boundary = !c.is_alphanumeric();
        }
        if want.is_none() && runs <= 3 {
            return 540 - runs * 40 - len.min(60);
        }
        if plain.chars().count() >= 4 && typo(&plain, name) {
            return 430 - len.min(60);
        }
    }
    0
}

/// True when `q` occurs in `name` with at most one wrong, missing, extra or
/// swapped letter.
fn typo(q: &str, name: &str) -> bool {
    let q: Vec<char> = q.chars().collect();
    let n = q.len();
    if n > 40 {
        return false;
    }
    let (mut before, mut last, mut cur): (Vec<u8>, Vec<u8>, Vec<u8>) =
        (vec![9; n + 1], (0..=n as u8).collect(), vec![0; n + 1]);
    let mut pc = '\0';
    for c in name.chars() {
        cur[0] = 0; // a match may start anywhere
        for i in 1..=n {
            let mut v = (last[i - 1] + (q[i - 1] != c) as u8).min(last[i] + 1).min(cur[i - 1] + 1);
            if i > 1 && q[i - 1] == pc && q[i - 2] == c {
                v = v.min(before[i - 2] + 1);
            }
            cur[i] = v;
        }
        if cur[n] <= 1 {
            return true;
        }
        std::mem::swap(&mut before, &mut last);
        std::mem::swap(&mut last, &mut cur);
        pc = c;
    }
    false
}

/// A parsed file query: words, plus an optional extension from "*.pdf" or ".pdf".
struct Terms {
    words: Vec<String>,
    ext: Option<String>,
}

fn terms(q: &str) -> Terms {
    let mut t = Terms { words: vec![], ext: None };
    for w in q.split_whitespace() {
        match w.strip_prefix("*.").or(w.strip_prefix("ext:")).or(w.strip_prefix('.')) {
            Some(e) if !e.is_empty() && e.len() < 8 && !e.contains('.') => t.ext = Some(format!(".{e}")),
            _ => t.words.push(w.to_owned()),
        }
    }
    t
}

fn name_score(name: &str, word: &str, dir: bool) -> i32 {
    let stem = if dir { name } else { name.rsplit_once('.').map_or(name, |s| s.0) };
    let base = if stem == word || name == word {
        700
    } else if name.starts_with(word) {
        610
    } else {
        let i = name.find(word).unwrap_or(0);
        if name[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric()) { 440 } else { 560 }
    };
    base - (name.len() as i32).min(80)
}

const OWN: [&str; 7] = ["desktop", "documents", "downloads", "pictures", "music", "videos", "source"];
/// Folders full of files that came with a tool or a package.
const LIBRARY: [&str; 6] =
    ["\\.", "\\site-packages\\", "\\dist-packages\\", "\\node_modules\\", "\\vendor\\", "\\target\\"];

/// Looks through every indexed file. Returns (score, id) pairs, best first.
fn files(ix: &Index, t: &Terms, home: &str, usage: &Usage) -> Vec<Hit> {
    // Keep the best few thousand by name alone, then look at whole paths.
    let mut best: BinaryHeap<Reverse<(i32, u32)>> = BinaryHeap::new();
    let mut keep = |s: i32, id: u32| {
        if best.len() < 3000 {
            best.push(Reverse((s, id)));
        } else if best.peek().is_some_and(|b| b.0.0 < s) {
            best.pop();
            best.push(Reverse((s, id)));
        }
    };
    let by_ext;
    let words: &[String] = if t.words.is_empty() {
        by_ext = [t.ext.clone().unwrap_or_default()];
        &by_ext
    } else {
        &t.words
    };
    for (n, w) in words.iter().enumerate() {
        if w.chars().count() < 2 && words.len() > 1 {
            continue;
        }
        ix.find(w, |id, name| {
            if t.ext.as_ref().is_some_and(|e| !name.ends_with(e.as_str())) {
                return;
            }
            // Words not in the name must be in the path, checked below.
            let mut s = name_score(name, w, ix.is_dir(id));
            for (m, o) in words.iter().enumerate() {
                if m != n {
                    match name.contains(o.as_str()) {
                        // Counted once, by the first word.
                        true if m < n => return,
                        true => s += 60,
                        false => s -= 90,
                    }
                }
            }
            keep(s, id);
        });
    }
    let mut out: Vec<Hit> = vec![];
    for Reverse((s, id)) in best.into_sorted_vec() {
        let Some(path) = ix.path(id) else { continue };
        let low = folded(&path);
        if !words.iter().all(|w| low.contains(w.as_str())) {
            continue;
        }
        let dir = ix.is_dir(id);
        let name = ix.name(id);
        let depth = path.bytes().filter(|b| *b == b'\\').count() as i32;
        let mut s = s - depth * 4 + if dir { 12 } else { 0 };
        if !home.is_empty() && low.starts_with(home) {
            s += 40;
            // The user's own folders come before anything a program put on the disk.
            let own = low[home.len()..].trim_start_matches('\\').split('\\').next().unwrap_or("");
            if OWN.contains(&own) || own.starts_with("onedrive") {
                s += 130;
            }
        }
        if LIBRARY.iter().any(|l| low.contains(l)) {
            s -= 150;
        }
        if low.contains("\\appdata\\") || low.contains("\\programdata\\") {
            s -= 130;
        } else if low.contains(":\\program files") {
            s -= 70;
        }
        let ext = low.rsplit_once('.').map_or("", |e| e.1);
        s += match ext {
            _ if dir => 0,
            "pdf" | "docx" | "doc" | "xlsx" | "xls" | "pptx" | "ppt" | "txt" | "md" | "csv" => 34,
            "jpg" | "jpeg" | "png" | "mp4" | "mkv" | "mov" | "mp3" | "flac" | "psd" | "zip" | "blend" => 18,
            "dll" | "sys" | "mui" | "pdb" | "obj" | "tmp" | "log" | "cache" | "map" | "lock" | "o" | "manifest" => -110,
            _ => 0,
        };
        s += usage.boost(&path);
        let parent = path.rsplit_once('\\').map_or("", |p| p.0);
        out.push(Hit::new(if dir { Kind::Folder } else { Kind::File }, name, parent, &path, s));
    }
    out.sort_by_key(|h| Reverse(h.score));
    out.truncate(ROWS * 3);
    out
}

/// One mistyped letter anywhere: one half of the word is still intact, so search
/// both halves and check what they find.
fn files_typo(ix: &Index, w: &str, home: &str, usage: &Usage) -> Vec<Hit> {
    let c: Vec<char> = w.chars().collect();
    if c.len() < 5 {
        return vec![];
    }
    let (a, b): (String, String) = (c[..c.len() / 2].iter().collect(), c[c.len() / 2..].iter().collect());
    let mut names = std::collections::BTreeSet::new();
    for half in [a, b] {
        ix.find(&half, |_, name| {
            if names.len() < 300 && typo(w, name) {
                names.insert(name.to_owned());
            }
        });
    }
    let mut out = vec![];
    for n in names.into_iter().take(40) {
        out.extend(files(ix, &Terms { words: vec![n], ext: None }, home, usage).into_iter().take(2));
    }
    out.iter_mut().for_each(|h| h.score -= 260);
    out.sort_by_key(|h| Reverse(h.score));
    out.truncate(ROWS);
    out
}

// ---- what the user opens often -----------------------------------------------

#[derive(Default)]
pub struct Usage(HashMap<String, (u32, u64)>);

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Usage {
    fn load() -> Usage {
        let s = std::fs::read_to_string(sys::data_dir().join("usage.txt")).unwrap_or_default();
        Usage(
            s.lines()
                .filter_map(|l| {
                    let mut p = l.splitn(3, '\t');
                    let (n, t) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
                    Some((p.next()?.to_owned(), (n, t)))
                })
                .collect(),
        )
    }
    /// Counts one use. Keeps the 300 most recent targets.
    pub fn bump(target: &str) {
        let mut u = Usage::load();
        let e = u.0.entry(target.to_owned()).or_default();
        *e = (e.0 + 1, now());
        let mut v: Vec<_> = u.0.into_iter().collect();
        v.sort_by_key(|e| Reverse(e.1.1));
        v.truncate(300);
        let s: String = v.iter().map(|(k, (n, t))| format!("{n}\t{t}\t{k}\n")).collect();
        let _ = std::fs::write(sys::data_dir().join("usage.txt"), s);
    }
    fn boost(&self, target: &str) -> i32 {
        let Some((n, t)) = self.0.get(target) else { return 0 };
        let days = now().saturating_sub(*t) / 86400;
        let recent = [60, 45, 30, 15].get((days / 3) as usize).copied().unwrap_or(0);
        (*n as i32 * 18).min(110) + recent
    }
}

// ---- apps and windows --------------------------------------------------------

/// Every launchable app, classic and Store alike, from the shell's own list.
fn list_apps() -> Vec<(String, String)> {
    unsafe {
        let mut v = vec![];
        let Ok(root) = SHCreateItemFromParsingName::<_, _, IShellItem>(windows::core::w!("shell:AppsFolder"), None) else {
            return v;
        };
        let Ok(e) = root.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return v };
        loop {
            let mut one = [None];
            if e.Next(&mut one, None).is_err() {
                break;
            }
            let Some(i) = one[0].take() else { break };
            if let (Ok(n), Ok(id)) =
                (i.GetDisplayName(SIGDN_NORMALDISPLAY), i.GetDisplayName(SIGDN_PARENTRELATIVEPARSING))
            {
                let (n, id) = (sys::take_pwstr(n), sys::take_pwstr(id));
                let web = id.starts_with("http");
                let low = n.to_lowercase();
                if !web && !low.starts_with("uninstall") && !n.contains('\t') && !n.contains('\n') {
                    v.push((n, id));
                }
            }
        }
        v
    }
}

fn cached_apps() -> Vec<(String, String)> {
    std::fs::read_to_string(sys::data_dir().join("apps.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t').map(|(a, b)| (a.to_owned(), b.to_owned())))
        .collect()
}

fn list_windows() -> Vec<(String, isize)> {
    unsafe extern "system" fn each(h: HWND, p: LPARAM) -> BOOL {
        use windows::Win32::Graphics::Dwm::*;
        unsafe {
            let v = &mut *(p.0 as *mut Vec<(String, isize)>);
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if IsWindowVisible(h).as_bool() && ex & WS_EX_TOOLWINDOW.0 == 0 && GetWindow(h, GW_OWNER).is_err() {
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
                let mut b = [0u16; 256];
                let n = GetWindowTextW(h, &mut b);
                if cloaked == 0 && n > 0 {
                    v.push((String::from_utf16_lossy(&b[..n as usize]), h.0 as isize));
                }
            }
            true.into()
        }
    }
    let mut v: Vec<(String, isize)> = vec![];
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

// ---- worker ------------------------------------------------------------------

pub struct Finder {
    tx: Sender<(u32, String)>,
}

/// Only one index build at a time.
static BUILDING: AtomicBool = AtomicBool::new(false);
/// When the list of installed apps was last read, in seconds.
static APPS_AT: AtomicU64 = AtomicU64::new(0);
static QUIT: AtomicBool = AtomicBool::new(false);

pub fn building() -> bool {
    BUILDING.load(Ordering::Relaxed)
}

/// Rebuilds the file index on a quiet background thread.
pub fn rebuild() {
    if BUILDING.swap(true, Ordering::AcqRel) {
        return;
    }
    let _ = std::thread::Builder::new().name("index".into()).stack_size(256 << 10).spawn(|| {
        use windows::Win32::System::Threading::*;
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
            // Efficient cores and clocks where the processor has them.
            let eco = THREAD_POWER_THROTTLING_STATE {
                Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
                StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            };
            let _ = SetThreadInformation(
                GetCurrentThread(),
                ThreadPowerThrottling,
                &eco as *const _ as _,
                size_of_val(&eco) as u32,
            );
        }
        let r = index::build(None, &|| QUIT.load(Ordering::Relaxed));
        BUILDING.store(false, Ordering::Release);
        if r.is_ok() {
            post(Ev::Indexed);
        }
    });
}

pub fn quit() {
    QUIT.store(true, Ordering::Relaxed);
}

impl Finder {
    pub fn open() -> Finder {
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("search".into()).stack_size(512 << 10).spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            work(rx);
            CoUninitialize();
        });
        Finder { tx }
    }
    pub fn ask(&self, id: u32, q: &str) {
        let _ = self.tx.send((id, q.to_owned()));
    }
}

fn work(rx: Receiver<(u32, String)>) {
    let usage = Usage::load();
    let home = std::env::var("USERPROFILE").map(|h| folded(&h)).unwrap_or_default();
    let fold_apps = |v: Vec<(String, String)>| -> Vec<(String, String, String)> {
        v.into_iter().map(|(n, id)| (folded(&n), n, id)).collect()
    };
    let mut old = cached_apps();
    let mut apps = fold_apps(old.clone());
    let wins: Vec<(String, String, isize)> =
        list_windows().into_iter().map(|(t, h)| (folded(&t), t, h)).collect();
    let mut ix = Index::open();
    if let Some(ix) = &mut ix {
        ix.catch_up();
    }
    // Installed apps rarely change, so the shell is asked again only now and then,
    // or soon when a search finds no app: it may have just been installed.
    let mut check = true;
    let mut missed = false;
    let mut next: Option<(u32, String)> = None;
    let mut last: Option<(u32, String)> = None;
    loop {
        let msg = match next.take() {
            Some(m) => m,
            None if check => match rx.recv_timeout(std::time::Duration::from_millis(250)) {
                Ok(m) => m,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {
                    // The user paused typing.
                    check = false;
                    let wait = if missed { 20 } else { 900 };
                    if !old.is_empty() && now() < APPS_AT.load(Ordering::Relaxed) + wait {
                        continue;
                    }
                    APPS_AT.store(now(), Ordering::Relaxed);
                    let new = list_apps();
                    if !new.is_empty() && new != old {
                        let s: String = new.iter().map(|(n, id)| format!("{n}\t{id}\n")).collect();
                        let _ = std::fs::write(sys::data_dir().join("apps.txt"), s);
                        apps = fold_apps(new.clone());
                        old = new;
                        match last.take() {
                            Some(m) => m,
                            None => continue,
                        }
                    } else {
                        continue;
                    }
                }
            },
            None => match rx.recv() {
                Ok(m) => m,
                Err(_) => break,
            },
        };
        // Skip to the newest keystroke.
        let (id, q) = rx.try_iter().last().unwrap_or(msg);
        last = Some((id, q.clone()));
        let hits = query(&q, &apps, &wins, ix.as_ref(), &home, &usage);
        missed = !q.trim().is_empty() && !hits.iter().any(|h| matches!(h.kind, Kind::App));
        check |= missed;
        let icons: Vec<String> = hits.iter().filter_map(|h| h.icon_path()).collect();
        post(Ev::Found(id, hits));
        for p in icons {
            if let Ok(m) = rx.try_recv() {
                next = Some(m);
                break;
            }
            if let Some(i) = sys::shell_icon(&p, 48) {
                post(Ev::HitIcon(p, i));
            }
        }
    }
    let stale = ix.as_ref().is_some_and(|i| {
        let day = 86400;
        i.delta() > 60_000 || i.age_secs() > 14 * day || (!i.live && i.age_secs() > day / 4)
    });
    drop(ix);
    if stale {
        rebuild();
    }
}

fn query(
    raw: &str,
    apps: &[(String, String, String)],
    wins: &[(String, String, isize)],
    ix: Option<&Index>,
    home: &str,
    usage: &Usage,
) -> Vec<Hit> {
    let raw = raw.trim();
    let q = folded(raw);
    let mut out = vec![];
    if q.is_empty() {
        // Nothing typed yet: offer what was used lately.
        let mut v: Vec<_> = usage.0.keys().map(|k| (usage.boost(k), k)).collect();
        v.sort_by_key(|e| Reverse((e.0, e.1.clone())));
        for (s, k) in v {
            if let Some(a) = apps.iter().find(|a| a.2 == *k) {
                out.push(Hit::new(Kind::App, &a.1, tr("App"), k, s));
            } else if k.get(1..3) == Some(":\\") {
                let p = std::path::Path::new(k);
                if let (Some(n), Ok(m)) = (p.file_name(), p.metadata()) {
                    let dir = p.parent().map(|p| p.display().to_string()).unwrap_or_default();
                    let kind = if m.is_dir() { Kind::Folder } else { Kind::File };
                    out.push(Hit::new(kind, &n.to_string_lossy(), &dir, k, s));
                }
            }
            if out.len() == 5 {
                break;
            }
        }
        return out;
    }
    if let Some(s) = calc::timer(raw) {
        let t = if s % 60 == 0 { trf("{} min", &[&(s / 60).to_string()]) } else { format!("{}:{:02}", s / 60, s % 60) };
        out.push(Hit::new(Kind::Timer, &trf("Start a {} timer", &[&t]), tr("Timer"), &s.to_string(), 1100));
    }
    if let Some(a) = calc::answer(raw) {
        out.push(Hit::new(Kind::Calc, &a, tr("Press Enter to copy"), &a, 1200));
    }
    let place = ["weather", "طقس", "الطقس"].iter().find_map(|w| {
        let rest = raw.get(w.len()..).filter(|_| raw[..w.len()].eq_ignore_ascii_case(w))?;
        (rest.is_empty() || rest.starts_with(' ')).then_some(rest.trim())
    });
    if let Some(p) = place {
        let (t, id) = match p {
            "" => (tr("Weather: type a city after it").into(), "weather?".into()),
            "off" | "إيقاف" => (tr("Turn weather off").into(), "weather:".into()),
            p => (trf("Show the weather for {}", &[p]), format!("weather:{p}")),
        };
        out.push(Hit::new(Kind::Command, &t, tr("From open-meteo.com"), &id, 1150));
    }
    for (f, n, id) in apps {
        let s = fuzzy(&q, f);
        if s > 0 {
            out.push(Hit::new(Kind::App, n, tr("App"), id, s + usage.boost(id)));
        }
    }
    for (f, t, h) in wins {
        let s = fuzzy(&q, f);
        // Loose matches on long titles are noise.
        if s >= 560 {
            out.push(Hit::new(Kind::Window, t, tr("Open window"), &h.to_string(), s - 40));
        }
    }
    for (list, kind, sub) in [(SETTINGS, Kind::Setting, tr("Settings")), (COMMANDS, Kind::Command, tr("Command"))] {
        for (t, keys, id) in list {
            // Keywords count from the start of any of their words.
            let key = q.len() > 2 && keys.match_indices(q.as_str()).any(|(i, _)| i == 0 || keys.as_bytes()[i - 1] == b' ');
            let ar = in_arabic(t).map_or(0, |a| fuzzy(&q, &folded(a)));
            let s = fuzzy(&q, &t.to_lowercase()).max(ar).max(if key { 560 } else { 0 });
            if s >= 500 || (s > 0 && q.len() > 4) {
                let id = if kind == Kind::Setting { format!("ms-settings:{id}") } else { id.to_string() };
                out.push(Hit::new(kind, tr(t), sub, &id, s - 70 + usage.boost(&id)));
            }
        }
    }
    if let Some(ix) = ix {
        let t = terms(&q);
        if t.ext.is_some() || t.words.iter().any(|w| w.len() > 1) {
            let mut f = files(ix, &t, home, usage);
            if f.is_empty() && t.words.len() == 1 && out.is_empty() {
                f = files_typo(ix, &t.words[0], home, usage);
            }
            out.extend(f);
        }
    }
    out.sort_by_key(|h| Reverse(h.score));
    out.dedup_by(|a, b| a.kind == b.kind && a.target == b.target);
    out.truncate(ROWS - 1);
    out.push(Hit::new(Kind::Web, &trf("Search the web for \u{201c}{}\u{201d}", &[raw]), tr("Browser"), raw, 0));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn best<'a>(q: &str, names: &[&'a str]) -> &'a str {
        names.iter().max_by_key(|n| fuzzy(&folded(q), &folded(n))).unwrap()
    }

    #[test]
    fn app_matching() {
        let apps = ["Visual Studio Code", "Visual Studio 2022", "Google Chrome", "Discord", "Paint", "Blender 4.3",
            "Notepad", "Spotify", "Steam", "Settings", "Snipping Tool", "Calculator"];
        for (q, a) in [
            ("vsc", "Visual Studio Code"),
            ("code", "Visual Studio Code"),
            ("chrome", "Google Chrome"),
            ("disc", "Discord"),
            ("dsicord", "Discord"),
            ("spotfy", "Spotify"),
            ("studio 2022", "Visual Studio 2022"),
            ("note", "Notepad"),
            ("snip", "Snipping Tool"),
            ("blndr", "Blender 4.3"),
        ] {
            assert_eq!(best(q, &apps), a, "{q}");
        }
        for a in apps {
            assert_eq!(fuzzy("zzzz", &folded(a)), 0);
        }
    }

    #[test]
    fn typos_are_one_letter_only() {
        assert!(typo("invocie", "march invoice 2025.pdf"));
        assert!(typo("invice", "march invoice 2025.pdf"));
        assert!(!typo("invqqce", "march invoice 2025.pdf"));
    }

    #[test]
    fn extension_filters() {
        for q in ["budget *.xlsx", "budget .xlsx", "ext:xlsx budget"] {
            let t = terms(q);
            assert_eq!((t.words, t.ext.as_deref()), (vec!["budget".to_owned()], Some(".xlsx")), "{q}");
        }
        assert_eq!(terms("report.final.pdf").words.len(), 1);
    }

    #[test]
    fn answers_come_first_and_web_comes_last() {
        let u = Usage::default();
        let h = query("12*12", &[], &[], None, "", &u);
        assert_eq!((h[0].kind, h[0].title.as_str()), (Kind::Calc, "144"));
        assert_eq!(h.last().unwrap().kind, Kind::Web);
        let h = query("dark mode", &[], &[], None, "", &u);
        assert_eq!(h[0].kind, Kind::Setting);
        let h = query("shutdown", &[], &[], None, "", &u);
        assert_eq!(h[0].target, "!shutdown");
        // Arabic names work whatever the language of Windows is.
        for (q, t) in [("بلوتوث", "Bluetooth"), ("اعدادات", "Winland settings"), ("الطاقة", "Power and battery")] {
            assert_eq!(query(q, &[], &[], None, "", &u)[0].title, t, "{q}");
        }
        assert_eq!(query("طقس الرياض", &[], &[], None, "", &u)[0].target, "weather:الرياض");
        assert_eq!(query("weather oslo", &[], &[], None, "", &u)[0].target, "weather:oslo");
    }
}
