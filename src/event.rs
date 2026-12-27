//! Messages from worker threads to the UI thread. The UI sleeps until one arrives.

use crate::gfx::Image;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_EVENTS: u32 = WM_APP + 1;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    /// Seconds.
    pub dur: f64,
    pub pos: f64,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub avatar: String,
    pub muted: bool,
    pub deaf: bool,
    pub speaking: bool,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Link {
    /// No Discord application configured.
    #[default]
    Off,
    /// Configured, Discord is not running.
    Waiting,
    /// Discord is showing its permission window.
    Asking,
    Ready,
    Failed(String),
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Call {
    pub channel: String,
    pub me: String,
    pub muted: bool,
    pub deaf: bool,
    pub peers: Vec<Peer>,
}

/// An app that is using the microphone or the camera right now.
#[derive(Clone, PartialEq, Debug)]
pub struct Capture {
    pub app: String,
    pub camera: bool,
    /// Seconds since it started.
    pub age: u64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sky {
    Clear,
    Cloud,
    Fog,
    Rain,
    Snow,
    Storm,
}

impl Sky {
    /// From the weather codes of the World Meteorological Organization.
    pub fn from_code(c: u64) -> Sky {
        match c {
            0 | 1 => Sky::Clear,
            45 | 48 => Sky::Fog,
            51..=67 | 80..=82 => Sky::Rain,
            71..=77 | 85 | 86 => Sky::Snow,
            95..=99 => Sky::Storm,
            _ => Sky::Cloud,
        }
    }
}

pub struct Day {
    /// Such as "2026-01-31".
    pub date: String,
    pub sky: Sky,
    pub high: i32,
    pub low: i32,
}

pub struct Weather {
    pub place: String,
    pub temp: i32,
    pub sky: Sky,
    pub day: bool,
    /// The next days, without today.
    pub days: Vec<Day>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Update {
    Unknown,
    Checking,
    Latest,
    New(String),
    Failed,
}

pub enum Drag {
    Enter,
    Leave,
    Drop(Vec<PathBuf>),
}

pub enum Ev {
    Track(Option<Track>),
    Cover(Option<Image>),
    Volume { level: f32, muted: bool, ours: bool },
    Mic { muted: bool },
    AudioDevice,
    Captures(Vec<Capture>),
    Link(Link),
    Call(Option<Call>),
    Avatar(String, Image),
    Drag(Drag),
    Found(u32, Vec<crate::search::Hit>),
    HitIcon(String, Image),
    ShelfIcon(PathBuf, Image),
    /// The place the user asked for: its name and position, or None when it was not found.
    Place(Option<(String, String)>),
    Weather(Option<Weather>),
    /// Song title they belong to, then the lines.
    Lyrics(String, Vec<(f64, String)>),
    Update(Update),
    /// A fresh file index is ready.
    Indexed,
}

static TX: OnceLock<Mutex<Sender<Ev>>> = OnceLock::new();
static WND: AtomicIsize = AtomicIsize::new(0);
/// Set while a wake-up is already queued, so bursts cost one message.
static PENDING: AtomicBool = AtomicBool::new(false);

pub fn init(tx: Sender<Ev>, hwnd: HWND) {
    let _ = TX.set(Mutex::new(tx));
    WND.store(hwnd.0 as isize, Ordering::Release);
}

pub fn post(ev: Ev) {
    if let Some(tx) = TX.get() {
        let _ = tx.lock().unwrap().send(ev);
        if !PENDING.swap(true, Ordering::AcqRel) {
            let h = HWND(WND.load(Ordering::Acquire) as *mut _);
            unsafe {
                let _ = PostMessageW(Some(h), WM_EVENTS, WPARAM(0), LPARAM(0));
            }
        }
    }
}

/// Call before draining the queue.
pub fn begin_drain() {
    PENDING.store(false, Ordering::Release);
}

/// Playback position that advances by itself, so no player is ever polled.
#[derive(Clone, Copy)]
pub struct Playhead {
    pub pos: f64,
    pub at: Instant,
}

impl Playhead {
    pub fn now(&self, t: &Track) -> f64 {
        let p = if t.playing { self.pos + self.at.elapsed().as_secs_f64() } else { self.pos };
        if t.dur > 0.0 { p.clamp(0.0, t.dur) } else { p.max(0.0) }
    }
}
