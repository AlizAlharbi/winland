//! State of the island and everything it reacts to. Drawing lives in `view.rs`.

use crate::audio::Audio;
use crate::event::*;
use crate::gfx::*;
use crate::lang::{arabic, tr, trf};
use crate::search::{Finder, Hit, Kind, Usage};
use crate::text::{Text, is_rtl};
use crate::{discord, media, online, search, sys};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

pub const BODY: Rgb = Rgb(7, 7, 9);
pub const GREEN: Rgb = Rgb(74, 222, 142);
pub const RED: Rgb = Rgb(255, 92, 97);
pub const AMBER: Rgb = Rgb(255, 184, 77);
/// Room around the body for the shadow, in layout units.
pub const MARGIN: f32 = 22.0;
/// Lyrics appear this many seconds early, about the time it takes to read ahead.
const LYRIC_LEAD: f64 = 0.25;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Act {
    Body,
    Toggle,
    Next,
    Prev,
    Seek,
    Player,
    Volume,
    Speaker,
    Mic,
    Deafen,
    Leave,
    IgnoreMic,
    Awake,
    NewTimer,
    TimerPlus,
    TimerPause,
    TimerStop,
    Search,
    Settings,
    Back,
    File(usize),
    ShelfClear,
    Row(usize),
    Opt(&'static str),
    Theme(u8),
    LinkPage,
    Portal,
    Field(usize),
    Connect,
    Unlink,
    Reindex,
    Weather,
    Update,
    MsgDrop,
    Quit,
    /// Not clickable, only names an animated value.
    Sel,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum View {
    Compact,
    Panel,
    Search,
    Settings,
    Link,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Hud {
    Volume,
    Track,
    /// icon, text, color
    Note(&'static str, String, Rgb),
    TimeUp,
    Drop,
    /// Sent by another program: title, text
    Message(String, String),
}

/// What the body shows. Two scenes are only drawn together while cross-fading.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Scene {
    Tucked,
    Idle,
    Music,
    Talk,
    Timer,
    Volume,
    Track,
    Note,
    Message,
    Drop,
    Panel,
    Search,
    Settings,
    Link,
}

pub struct Timer {
    pub total: Duration,
    pub end: Instant,
    pub paused: Option<Duration>,
}

impl Timer {
    pub fn left(&self, now: Instant) -> Duration {
        self.paused.unwrap_or(self.end.saturating_duration_since(now))
    }
}

/// A conversation: a Discord call, or any app that is listening to the microphone.
pub struct Talk {
    pub title: String,
    pub since: Instant,
    pub muted: bool,
    pub linked: bool,
    pub discord: bool,
}

#[derive(Default)]
pub struct Edit {
    pub s: String,
    /// Byte position of the caret.
    pub at: usize,
    pub all: bool,
}

impl Edit {
    pub fn insert(&mut self, t: &str) {
        if self.all {
            self.s.clear();
            self.at = 0;
            self.all = false;
        }
        let t: String = t.chars().filter(|c| !c.is_control()).take(512).collect();
        if self.s.len() + t.len() <= 1024 {
            self.s.insert_str(self.at, &t);
            self.at += t.len();
        }
    }
    fn left(&self) -> usize {
        self.s[..self.at].char_indices().next_back().map_or(0, |c| c.0)
    }
    fn right(&self) -> usize {
        self.s[self.at..].chars().next().map_or(self.at, |c| self.at + c.len_utf8())
    }
    fn word_left(&self) -> usize {
        let t = self.s[..self.at].trim_end();
        t.rfind(' ').map_or(0, |i| i + 1)
    }
    fn word_right(&self) -> usize {
        let t = &self.s[self.at..];
        let word = t.len() - t.trim_start().len();
        t[word..].find(' ').map_or(self.s.len(), |i| self.at + word + i)
    }
    /// Returns true when the text changed.
    pub fn key(&mut self, vk: u16, ctrl: bool) -> bool {
        // Arrows move the way they point, also where the text runs to the left.
        let vk = match vk {
            37 if is_rtl(&self.s) => 39,
            39 if is_rtl(&self.s) => 37,
            v => v,
        };
        let old = self.s.len();
        match vk {
            8 | 46 if self.all => {
                self.s.clear();
                self.at = 0;
            }
            8 => {
                let l = if ctrl { self.word_left() } else { self.left() };
                self.s.drain(l..self.at);
                self.at = l;
            }
            46 => {
                let r = self.right();
                self.s.drain(self.at..r);
            }
            37 => self.at = if ctrl { self.word_left() } else { self.left() },
            39 => self.at = if ctrl { self.word_right() } else { self.right() },
            36 => self.at = 0,
            35 => self.at = self.s.len(),
            _ => return false,
        }
        self.all = false;
        self.s.len() != old
    }
    pub fn utf16_at(&self) -> usize {
        self.s[..self.at].encode_utf16().count()
    }
}

/// What the window has to do after the app handled something.
#[derive(Default)]
pub struct Wants {
    pub focus: Option<bool>,
    pub drag_out: Option<Vec<PathBuf>>,
    pub quit: bool,
    pub switch_to: Option<isize>,
}

pub struct App {
    pub hwnd: windows::Win32::Foundation::HWND,
    pub cfg: sys::Config,
    pub text: Text,
    pub icons: HashMap<(usize, u16), Rc<Mask>>,
    /// Pictures at the exact size they are drawn, with the original they came from.
    pub fitted: HashMap<(usize, i32), (Rc<Image>, Rc<Image>, bool)>,
    pub audio: Option<Audio>,
    media: Sender<media::Cmd>,
    discord: discord::Discord,

    pub track: Option<Track>,
    pub head: Playhead,
    pub cover: Option<Rc<Image>>,
    pub accent: Rgb,
    pub system_accent: Rgb,
    quiet_since: Instant,
    pub vol: f32,
    pub vol_muted: bool,
    pub mic_muted: bool,
    captures: Vec<(Capture, Instant)>,
    pub link: Link,
    pub call: Option<Call>,
    call_since: Instant,
    pub avatars: HashMap<String, Rc<Image>>,
    pub timer: Option<Timer>,
    pub shelf: Vec<(PathBuf, Option<Rc<Image>>)>,
    pub awake: bool,
    pub battery: Option<(u8, bool)>,
    pub cpu: f32,
    pub ram: f32,
    cpu_last: (u64, u64),
    /// Bytes per second, down and up, while the clock panel is open.
    pub net: (f64, f64),
    net_last: Option<(u64, u64, Instant)>,
    pub weather: Option<Weather>,
    weather_due: Instant,
    pub lyrics: Vec<(f64, String)>,
    /// The song the lyrics were asked for.
    lyrics_for: String,
    pub update: Update,
    /// Messages from other programs, oldest first.
    pub messages: Vec<(String, String)>,
    pub quiet: Option<Instant>,
    /// Which line of the lyrics is on screen.
    pub lyric_drawn: usize,

    pub view: View,
    pub hud: Option<(Hud, Instant)>,
    pub covered: bool,
    pub peek: bool,
    pub scene: Scene,
    pub prev: Option<Scene>,
    pub note: Hud,
    pub xf: Spring,
    pub w: Spring,
    pub h: Spring,
    pub r: Spring,
    pub top: Spring,
    pub bub: Spring,
    pub bub_scene: Scene,
    pub ease: HashMap<(Act, u8), (Spring, bool)>,
    pub zones: Vec<(Rect, Act)>,
    pub hot: Option<Act>,
    pub down: Option<Act>,
    pub mouse: (f32, f32),
    /// Theme in use. Glass needs the transparency effects of Windows.
    pub look: Look,
    /// When the light in liquid glass last followed the pointer.
    lit_at: Instant,
    pub transparency: bool,
    pub inside: bool,
    leave_at: Option<Instant>,
    enter_at: Option<Instant>,
    /// Value under the finger while a slider is dragged.
    pub drag_val: f32,
    pub bars: [f32; 4],
    /// Where the bars were drawn, in device pixels, and whether only they changed.
    pub bars_rect: Option<Rect>,
    pub bars_only: bool,
    /// The cover is travelling between two scenes and is drawn on its own.
    pub flying: bool,
    /// Center and radius of the second activity in the last frame, in device pixels.
    pub drop_at: Option<(f32, f32, f32)>,
    bars_at: Instant,

    pub query: Edit,
    pub fields: [Edit; 2],
    pub field: usize,
    pub hits: Vec<Hit>,
    /// Last key press. The caret stays lit while typing.
    pub typed_at: Instant,
    pub sel: usize,
    pub confirm: bool,
    pub finder: Option<Finder>,
    asked: u32,
    pub hit_icons: HashMap<String, Rc<Image>>,
    pub indexed: bool,

    pub dirty: bool,
    pub calm: bool,
    pub hotkey: String,
    tick_at: Instant,
    pub wants: Wants,
}

pub fn clock(d: u64) -> String {
    if d >= 3600 { format!("{}:{:02}:{:02}", d / 3600, d / 60 % 60, d % 60) } else { format!("{}:{:02}", d / 60, d % 60) }
}

/// Runs something slow away from the UI thread.
fn aside(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("aside".into()).stack_size(512 << 10).spawn(move || unsafe {
        use windows::Win32::System::Com::*;
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        f();
        CoUninitialize();
    });
}

impl App {
    pub fn new(cfg: sys::Config, media: Sender<media::Cmd>, discord: discord::Discord) -> windows::core::Result<App> {
        let now = Instant::now();
        Ok(App {
            hwnd: Default::default(),
            text: Text::new()?,
            icons: HashMap::new(),
            fitted: HashMap::new(),
            audio: None,
            media,
            discord,
            track: None,
            head: Playhead { pos: 0.0, at: now },
            cover: None,
            accent: WHITE,
            system_accent: WHITE,
            quiet_since: now,
            vol: 0.0,
            vol_muted: false,
            mic_muted: false,
            captures: vec![],
            link: Link::Off,
            call: None,
            call_since: now,
            avatars: HashMap::new(),
            timer: None,
            shelf: vec![],
            awake: false,
            battery: None,
            cpu: 0.0,
            ram: 0.0,
            cpu_last: (0, 0),
            net: (0.0, 0.0),
            net_last: None,
            weather: None,
            weather_due: now,
            lyrics: vec![],
            lyrics_for: String::new(),
            update: Update::Unknown,
            messages: vec![],
            quiet: None,
            lyric_drawn: 0,
            view: View::Compact,
            hud: None,
            covered: false,
            peek: false,
            scene: Scene::Idle,
            prev: None,
            note: Hud::Volume,
            xf: Spring::new(1.0, 18.0, 1.0, 0.004),
            w: Spring::new(60.0, 17.0, 0.78, 0.15),
            h: Spring::new(10.0, 17.0, 0.85, 0.15),
            r: Spring::new(5.0, 17.0, 1.0, 0.1),
            top: Spring::new(-20.0, 17.0, 0.85, 0.1),
            bub: Spring::new(0.0, 13.0, 0.72, 0.004),
            bub_scene: Scene::Idle,
            ease: HashMap::new(),
            zones: vec![],
            hot: None,
            down: None,
            mouse: (-1.0, -1.0),
            look: Look::Black,
            lit_at: Instant::now(),
            transparency: false,
            inside: false,
            leave_at: None,
            enter_at: None,
            drag_val: 0.0,
            bars: [0.0; 4],
            bars_rect: None,
            bars_only: false,
            flying: false,
            drop_at: None,
            bars_at: now,
            query: Edit::default(),
            fields: Default::default(),
            field: 0,
            hits: vec![],
            typed_at: now,
            sel: 0,
            confirm: false,
            finder: None,
            asked: 0,
            hit_icons: HashMap::new(),
            indexed: true,
            dirty: true,
            calm: false,
            hotkey: "Alt+Space".into(),
            tick_at: now,
            wants: Wants::default(),
            cfg,
        })
    }

    // ---- what to show --------------------------------------------------------

    pub fn talk(&self) -> Option<Talk> {
        if let Some(c) = &self.call {
            return Some(Talk {
                title: c.channel.clone(),
                since: self.call_since,
                muted: c.muted,
                linked: true,
                discord: true,
            });
        }
        if !self.cfg.on("show_mic_use", true) {
            return None;
        }
        let ignored = self.cfg.get("ignore_mic").unwrap_or("");
        let c = self
            .captures
            .iter()
            .filter(|c| !c.0.camera)
            .find(|c| !ignored.split(',').any(|i| i.trim().eq_ignore_ascii_case(&c.0.app)))?;
        Some(Talk {
            title: c.0.app.clone(),
            since: c.1,
            muted: self.mic_muted,
            linked: false,
            discord: c.0.app.to_lowercase().contains("discord"),
        })
    }

    pub fn camera_on(&self) -> bool {
        self.captures.iter().any(|c| c.0.camera)
    }

    /// Music counts as an activity while it plays and for a minute after a pause.
    pub fn music(&self) -> bool {
        self.track.as_ref().is_some_and(|t| {
            !t.title.is_empty() && (t.playing || self.quiet_since.elapsed() < Duration::from_secs(60))
        })
    }

    /// Activities by importance: the first gets the pill, the second the bubble.
    fn activities(&self) -> [Option<Scene>; 2] {
        let mut it = [
            self.talk().map(|_| Scene::Talk),
            self.music().then_some(Scene::Music),
            self.timer.as_ref().map(|_| Scene::Timer),
        ]
        .into_iter()
        .flatten();
        [it.next(), it.next()]
    }

    fn want_scene(&self) -> Scene {
        match self.view {
            View::Panel => return Scene::Panel,
            View::Search => return Scene::Search,
            View::Settings => return Scene::Settings,
            View::Link => return Scene::Link,
            View::Compact => {}
        }
        if let Some((h, _)) = &self.hud {
            return match h {
                Hud::Volume => Scene::Volume,
                Hud::Track => Scene::Track,
                Hud::Note(..) | Hud::TimeUp => Scene::Note,
                Hud::Drop => Scene::Drop,
                Hud::Message(..) => Scene::Message,
            };
        }
        if self.covered && !self.peek {
            return Scene::Tucked;
        }
        self.activities()[0].unwrap_or(Scene::Idle)
    }

    /// Points every spring at where the current state wants it.
    pub fn retarget(&mut self) {
        let s = self.want_scene();
        if s != self.scene {
            // Going back to the scene that is still fading out just turns around.
            let back = self.prev == Some(s);
            self.prev = Some(self.scene);
            self.scene = s;
            self.xf.v = if back { 1.0 - self.xf.v } else { 0.0 };
            self.xf.to = 1.0;
        }
        if let Some((h @ (Hud::Note(..) | Hud::TimeUp | Hud::Message(..)), _)) = &self.hud {
            self.note = h.clone();
        }
        let (w, h, r) = self.size(s);
        let grow = w * h > self.w.v * self.h.v;
        let (f, d) = if grow { (17.5, 0.76) } else { (21.0, 0.92) };
        self.w.tune(f, d);
        self.h.tune(f, d + 0.06);
        self.r.tune(f, 1.0);
        self.w.to = w;
        self.h.to = h;
        self.r.to = r;
        self.top.to = if s == Scene::Tucked { 0.0 } else { 8.0 };
        let second = match s {
            Scene::Talk | Scene::Music | Scene::Timer => self.activities()[1],
            _ => None,
        };
        if let Some(b) = second {
            self.bub_scene = b;
        }
        self.bub.to = second.is_some() as u8 as f32;
        if self.calm {
            for s in [&mut self.w, &mut self.h, &mut self.r, &mut self.top, &mut self.bub, &mut self.xf] {
                s.snap(s.to);
            }
        }
    }

    /// Advances all motion. True while anything still moves.
    pub fn step(&mut self, dt: f32) -> bool {
        let mut m = false;
        for s in [&mut self.w, &mut self.h, &mut self.r, &mut self.top, &mut self.bub, &mut self.xf] {
            m |= s.step(dt);
        }
        for (s, _) in self.ease.values_mut() {
            if self.calm {
                s.snap(s.to);
            }
            m |= s.step(dt);
        }
        if self.xf.done() {
            self.prev = None;
        }
        m
    }

    pub fn moving(&self) -> bool {
        [&self.w, &self.h, &self.r, &self.top, &self.bub, &self.xf].iter().any(|s| !s.done())
            || self.ease.values().any(|s| !s.0.done())
    }

    // ---- time ----------------------------------------------------------------

    /// Is the live level meter on screen?
    fn bars_live(&self) -> bool {
        matches!(self.scene, Scene::Music | Scene::Panel | Scene::Track)
            && self.track.as_ref().is_some_and(|t| t.playing)
            && self.cfg.on("visualizer", true)
            && !self.calm
    }

    /// When the island next has something to do by itself. None means never:
    /// the thread then sleeps until Windows or the user wakes it.
    pub fn next_wake(&self, now: Instant) -> Option<Instant> {
        let mut t: Vec<Instant> = vec![];
        if let Some((_, u)) = &self.hud {
            t.push(*u);
        }
        t.extend(self.leave_at);
        t.extend(self.enter_at);
        if let Some(x) = self.timer.as_ref().filter(|x| x.paused.is_none()) {
            t.push(x.end);
        }
        let playing = self.track.as_ref().is_some_and(|t| t.playing);
        let ticking = match self.scene {
            Scene::Panel => true,
            Scene::Talk | Scene::Timer => true,
            Scene::Tucked => false,
            _ => false,
        } || self.bub.to > 0.0 && self.bub_scene == Scene::Timer;
        if ticking {
            t.push(self.tick_at + Duration::from_secs(1));
        } else if matches!(self.scene, Scene::Search | Scene::Link) {
            t.push(self.tick_at + Duration::from_millis(530));
        } else if self.scene == Scene::Tucked && (playing || self.timer.is_some()) {
            t.push(self.tick_at + Duration::from_secs(5));
        } else if self.scene == Scene::Idle {
            let s = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let left = 60_000 - (s.wSecond as u64 * 1000 + s.wMilliseconds as u64).min(59_999);
            t.push(now + Duration::from_millis(left + 20));
        }
        t.extend(self.quiet);
        if self.scene == Scene::Panel && playing {
            // Lyrics turn the page exactly on time.
            if let Some(tr) = &self.track {
                let pos = self.head.now(tr) + LYRIC_LEAD;
                let next = self.lyrics.get(self.lyrics.partition_point(|l| l.0 <= pos));
                t.extend(next.map(|l| now + Duration::from_secs_f64((l.0 - pos).clamp(0.01, 600.0))));
            }
        }
        if self.scene == Scene::Music && !playing {
            t.push(self.quiet_since + Duration::from_secs(60));
        }
        if self.bars_live() {
            t.push(self.bars_at + Duration::from_millis(40));
        }
        t.into_iter().min()
    }

    pub fn tick(&mut self, now: Instant) {
        if self.hud.as_ref().is_some_and(|h| now >= h.1) {
            self.hud = None;
            self.dirty = true;
        }
        if self.leave_at.is_some_and(|t| now >= t) {
            self.leave_at = None;
            self.peek = false;
            if matches!(self.view, View::Panel | View::Settings) && self.down.is_none() {
                self.show(View::Compact);
            }
            self.dirty = true;
        }
        if self.enter_at.is_some_and(|t| now >= t) {
            self.enter_at = None;
            if self.scene == Scene::Tucked {
                self.peek = true;
            } else if self.cfg.on("hover_open", false) && self.view == View::Compact {
                self.show(View::Panel);
            }
            self.dirty = true;
        }
        if self.timer.as_ref().is_some_and(|t| t.paused.is_none() && now >= t.end) {
            self.timer = None;
            self.hud = Some((Hud::TimeUp, now + Duration::from_secs(45)));
            unsafe {
                use windows::Win32::System::Diagnostics::Debug::MessageBeep;
                use windows::Win32::UI::WindowsAndMessaging::MB_ICONASTERISK;
                let _ = MessageBeep(MB_ICONASTERISK);
            }
            self.dirty = true;
        }
        if self.quiet.is_some_and(|t| now >= t) {
            self.quiet = None;
            self.dirty = true;
        }
        if now >= self.weather_due && matches!(self.scene, Scene::Idle | Scene::Panel) {
            self.fetch_weather(now);
        }
        if self.lyric_at() != self.lyric_drawn {
            self.dirty = true;
        }
        if self.bars_live() && now.duration_since(self.bars_at) >= Duration::from_millis(38) {
            self.bars_at = now;
            let p = self.audio.as_mut().map_or(0.0, |a| a.peak());
            // Square root opens up quiet passages. Each bar follows with its own
            // weight and drift so the group feels alive without an FFT.
            let l = p.sqrt();
            let ms = self.head.at.elapsed().as_millis() as f32;
            for (i, b) in self.bars.iter_mut().enumerate() {
                let sway = 0.72 + 0.28 * (ms / [167.0, 113.0, 141.0, 97.0][i] + i as f32 * 1.7).sin();
                let t = (l * sway * [0.86, 1.08, 1.0, 0.78][i]).min(1.0);
                *b += (t - *b) * if t > *b { 0.7 } else { 0.3 };
            }
            self.bars_only = true;
        } else if !self.bars_live() && self.bars != [0.0; 4] {
            self.bars = [0.0; 4];
            if let Some(a) = &mut self.audio {
                a.drop_meter();
            }
            self.dirty = true;
        }
        if now.duration_since(self.tick_at) >= Duration::from_millis(500) {
            self.tick_at = now;
            self.dirty = true;
            if self.scene == Scene::Panel && !self.music() {
                self.read_load();
            }
        }
    }

    fn read_load(&mut self) {
        use windows::Win32::Foundation::FILETIME;
        use windows::Win32::System::SystemInformation::*;
        use windows::Win32::System::Threading::GetSystemTimes;
        let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        let v = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        unsafe {
            if GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)).is_ok() {
                let (idle, all) = (v(i), v(k) + v(u));
                let (di, da) = (idle.wrapping_sub(self.cpu_last.0), all.wrapping_sub(self.cpu_last.1));
                if self.cpu_last.1 != 0 && da > 0 {
                    self.cpu = 1.0 - (di as f32 / da as f32).clamp(0.0, 1.0);
                }
                self.cpu_last = (idle, all);
            }
            let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
            if GlobalMemoryStatusEx(&mut m).is_ok() {
                self.ram = m.dwMemoryLoad as f32 / 100.0;
            }
        }
        if let Some((down, up)) = sys::traffic() {
            let now = Instant::now();
            if let Some((d, u, at)) = self.net_last {
                let s = (now - at).as_secs_f64().max(0.1);
                self.net = (down.saturating_sub(d) as f64 / s, up.saturating_sub(u) as f64 / s);
            }
            self.net_last = Some((down, up, now));
        }
    }

    // ---- weather, lyrics, messages ----------------------------------------------

    fn fetch_weather(&mut self, now: Instant) {
        self.weather_due = now + Duration::from_secs(1800);
        let (Some(name), Some(at)) = (self.cfg.get("weather_place"), self.cfg.get("weather_at")) else { return };
        let (name, at) = (name.to_owned(), at.to_owned());
        aside(move || post(Ev::Weather(online::weather(&name, &at))));
    }

    /// "weather:Riyadh" from the search bar. An empty name turns it off.
    fn set_weather(&mut self, name: &str) {
        if name.is_empty() {
            self.cfg.unset("weather_place");
            self.cfg.unset("weather_at");
            self.weather = None;
            self.flash(Hud::Note(crate::icons::CLOUD, tr("Weather is off").into(), WHITE), 1500);
            return;
        }
        let name = name.to_owned();
        aside(move || post(Ev::Place(online::find_place(&name))));
    }

    fn want_lyrics(&mut self) {
        let Some(t) = &self.track else {
            self.lyrics = vec![];
            self.lyrics_for = String::new();
            return;
        };
        let song = format!("{}\n{}", t.title, t.artist);
        if song == self.lyrics_for && self.cfg.on("lyrics", false) {
            return;
        }
        self.lyrics = vec![];
        self.lyrics_for = String::new();
        // Some players send the length a moment after the title.
        if self.cfg.on("lyrics", false) && t.playing && t.dur > 30.0 && !t.artist.is_empty() {
            let (title, artist, dur) = (t.title.clone(), t.artist.clone(), t.dur);
            self.lyrics_for = song.clone();
            aside(move || post(Ev::Lyrics(song, online::lyrics(&title, &artist, dur))));
        }
    }

    /// Lines sung so far, so 0 is before the first one.
    pub fn lyric_at(&self) -> usize {
        let Some(t) = self.track.as_ref().filter(|_| !self.lyrics.is_empty()) else { return 0 };
        let pos = self.head.now(t) + LYRIC_LEAD;
        self.lyrics.partition_point(|l| l.0 <= pos)
    }

    /// A command from another program, see `main::tell`.
    pub fn told(&mut self, s: &str) {
        self.dirty = true;
        let mut p = s.split('\0');
        match p.next().unwrap_or("") {
            "--notify" => {
                let mut cut = |n: usize| -> String {
                    p.next().unwrap_or("").chars().map(|c| if c.is_control() { ' ' } else { c }).take(n).collect()
                };
                let (title, text) = (cut(80), cut(300));
                if title.trim().is_empty() {
                    return;
                }
                if self.messages.len() == 20 {
                    self.messages.remove(0);
                }
                self.messages.push((title.clone(), text.clone()));
                if self.quiet.is_none() {
                    self.flash(Hud::Message(title, text), 5000);
                }
            }
            "--quiet" => self.set_quiet(p.next().and_then(|m| m.parse().ok()).unwrap_or(60)),
            "--search" => self.show(View::Search),
            "--open" => self.show(View::Panel),
            _ => {}
        }
    }

    fn set_quiet(&mut self, minutes: u64) {
        let minutes = minutes.min(24 * 60);
        self.quiet = (minutes > 0).then(|| Instant::now() + Duration::from_secs(minutes * 60));
        let t = match minutes {
            0 => tr("Quiet mode is off").into(),
            60 => tr("Quiet for an hour").into(),
            m => trf("Quiet for {} minutes", &[&m.to_string()]),
        };
        self.flash(Hud::Note(crate::icons::MOON, t, WHITE), 1500);
    }

    // ---- views ---------------------------------------------------------------

    pub fn show(&mut self, v: View) {
        if v == self.view {
            return;
        }
        let old = std::mem::replace(&mut self.view, v);
        self.leave_at = None;
        self.dirty = true;
        self.down = None;
        if old == View::Search {
            // Everything search used goes away with it.
            self.finder = None;
            self.hits = vec![];
            self.hit_icons = HashMap::new();
            self.query = Edit::default();
            self.confirm = false;
        }
        match v {
            View::Search => {
                self.hud = None;
                self.sel = 0;
                self.finder = Some(Finder::open());
                self.ask();
            }
            View::Panel => {
                self.hud = None;
                self.cpu_last = (0, 0);
                self.net_last = None;
                self.net = (0.0, 0.0);
                self.read_load();
            }
            View::Link => {
                self.fields = [Edit::default(), Edit::default()];
                self.fields[0].s = self.cfg.get("discord_id").unwrap_or("").into();
                self.fields[0].at = self.fields[0].s.len();
                self.field = 0;
            }
            _ => {}
        }
        let typing = |v: View| matches!(v, View::Search | View::Link);
        if typing(v) != typing(old) {
            self.wants.focus = Some(typing(v));
        }
        if v == View::Compact && !self.inside {
            self.peek = false;
        }
    }

    pub fn flash(&mut self, h: Hud, ms: u64) {
        if self.view == View::Compact && !matches!(self.hud, Some((Hud::TimeUp | Hud::Drop, _))) {
            self.hud = Some((h, Instant::now() + Duration::from_millis(ms)));
        }
        self.dirty = true;
    }

    fn ask(&mut self) {
        self.asked = self.asked.wrapping_add(1);
        self.confirm = false;
        if let Some(f) = &self.finder {
            f.ask(self.asked, &self.query.s);
        }
    }

    // ---- events from the workers ----------------------------------------------

    pub fn event(&mut self, e: Ev) {
        self.dirty = true;
        let now = Instant::now();
        match e {
            Ev::Track(t) => {
                let was = self.track.as_ref().is_some_and(|t| t.playing);
                let is = t.as_ref().is_some_and(|t| t.playing);
                if was && !is {
                    self.quiet_since = now;
                }
                let changed = match (&self.track, &t) {
                    (Some(a), Some(b)) => a.title != b.title || a.artist != b.artist,
                    (None, Some(_)) => true,
                    _ => false,
                };
                self.head = Playhead { pos: t.as_ref().map_or(0.0, |t| t.pos), at: now };
                if t.is_none() {
                    self.cover = None;
                }
                let named = t.as_ref().is_some_and(|t| !t.title.is_empty());
                self.track = t;
                self.want_lyrics();
                if changed && named && is && self.quiet.is_none() && self.cfg.on("track_hud", true) {
                    self.flash(Hud::Track, 2600);
                }
            }
            Ev::Cover(c) => {
                self.accent = c.as_ref().map_or(self.system_accent, |c| c.accent());
                self.cover = c.map(Rc::new);
            }
            Ev::Volume { level, muted, ours } => {
                let moved = (level - self.vol).abs() > 0.001 || muted != self.vol_muted;
                self.vol = level;
                self.vol_muted = muted;
                if moved && !ours && self.cfg.on("volume_hud", true) {
                    self.flash(Hud::Volume, 1500);
                }
            }
            Ev::Mic { muted } => {
                if self.mic_muted != muted {
                    self.mic_muted = muted;
                    if self.call.is_none() {
                        self.mic_note(muted);
                    }
                }
            }
            Ev::AudioDevice => {
                if let Some(a) = &mut self.audio {
                    a.rebind();
                    (self.vol, self.vol_muted) = a.volume();
                    self.mic_muted = a.mic_muted();
                }
            }
            Ev::Captures(v) => {
                if v.iter().any(|c| c.app.to_lowercase().contains("discord")) {
                    self.discord.send(discord::Cmd::Nudge);
                }
                if let Some(c) = v.iter().find(|c| c.camera).filter(|_| !self.camera_on()) {
                    let t = trf("{} turned the camera on", &[&c.app]);
                    self.flash(Hud::Note(crate::icons::CAMERA, t, GREEN), 2600);
                }
                self.captures = v
                    .into_iter()
                    .map(|c| {
                        let at = now.checked_sub(Duration::from_secs(c.age)).unwrap_or(now);
                        (c, at)
                    })
                    .collect();
            }
            Ev::Link(l) => self.link = l,
            Ev::Call(c) => {
                match (&self.call, &c) {
                    (None, Some(_)) => self.call_since = now,
                    (Some(a), Some(b)) if a.channel != b.channel => self.call_since = now,
                    (Some(a), Some(b)) if a.muted != b.muted => self.mic_note(b.muted),
                    _ => {}
                }
                match &c {
                    Some(c) => self.avatars.retain(|k, _| c.peers.iter().any(|p| p.id == *k)),
                    None => self.avatars = HashMap::new(),
                }
                self.call = c;
            }
            Ev::Avatar(id, i) => {
                if self.call.as_ref().is_some_and(|c| c.peers.iter().any(|p| p.id == id)) {
                    self.avatars.insert(id, Rc::new(i));
                }
            }
            Ev::Drag(d) => match d {
                Drag::Enter => {
                    self.show(View::Compact);
                    self.hud = Some((Hud::Drop, now + Duration::from_secs(120)));
                }
                Drag::Leave => self.hud = None,
                Drag::Drop(v) => {
                    self.hud = None;
                    self.add_files(v);
                }
            },
            Ev::Found(id, h) => {
                if id == self.asked && self.view == View::Search {
                    let keep: HashSet<String> = h.iter().filter_map(|h| h.icon_path()).collect();
                    self.hit_icons.retain(|k, _| keep.contains(k));
                    self.hits = h;
                    self.sel = 0;
                }
            }
            Ev::HitIcon(p, i) => {
                if self.view == View::Search {
                    self.hit_icons.insert(p, Rc::new(i));
                }
            }
            Ev::ShelfIcon(p, i) => {
                if let Some(s) = self.shelf.iter_mut().find(|s| s.0 == p) {
                    s.1 = Some(Rc::new(i));
                }
            }
            Ev::Place(None) => self.flash(Hud::Note(crate::icons::CLOUD, tr("Could not find that place").into(), WHITE), 2400),
            Ev::Place(Some((name, at))) => {
                self.flash(Hud::Note(crate::icons::CLOUD, trf("Weather for {}", &[&name]), WHITE), 1800);
                self.cfg.set("weather_place", name);
                self.cfg.set("weather_at", at);
                self.fetch_weather(now);
            }
            Ev::Weather(w) => {
                // Offline right now? Keep what we have and try again sooner.
                match w {
                    Some(w) if self.cfg.get("weather_at").is_some() => self.weather = Some(w),
                    Some(_) => {}
                    None => self.weather_due = now + Duration::from_secs(300),
                }
            }
            Ev::Lyrics(song, l) => {
                if song == self.lyrics_for {
                    self.lyrics = l;
                }
            }
            Ev::Update(u) => self.update = u,
            Ev::Indexed => {
                self.indexed = true;
                if self.view == View::Search {
                    // Reopen so the new index is used at once.
                    self.finder = Some(Finder::open());
                    self.ask();
                }
            }
        }
    }

    fn mic_note(&mut self, muted: bool) {
        let (i, t, c) = if muted {
            (crate::icons::MIC_OFF, tr("Microphone muted"), RED)
        } else {
            (crate::icons::MIC, tr("Microphone on"), GREEN)
        };
        self.flash(Hud::Note(i, t.into(), c), 1300);
    }

    fn add_files(&mut self, v: Vec<PathBuf>) {
        let mut new = vec![];
        for p in v {
            if !self.shelf.iter().any(|s| s.0 == p) && self.shelf.len() < 24 {
                self.shelf.push((p.clone(), None));
                new.push(p);
            }
        }
        let n = self.shelf.len();
        let t = if n == 1 { tr("1 file on the shelf").into() } else { trf("{} files on the shelf", &[&n.to_string()]) };
        self.flash(Hud::Note(crate::icons::TRAY, t, WHITE), 1500);
        aside(move || {
            for p in new {
                if let Some(i) = sys::shell_icon(&p.display().to_string(), 64) {
                    post(Ev::ShelfIcon(p, i));
                }
            }
        });
    }

    pub fn power(&mut self) {
        use windows::Win32::System::Power::*;
        let mut s = SYSTEM_POWER_STATUS::default();
        unsafe {
            if GetSystemPowerStatus(&mut s).is_err() || s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 {
                self.battery = None;
                return;
            }
        }
        let new = (s.BatteryLifePercent, s.ACLineStatus == 1);
        let old = self.battery.replace(new);
        let Some(old) = old else { return };
        let low = |l: u8| old.0 > l && new.0 <= l;
        if old.1 != new.1 {
            let t = if new.1 { trf("Charging, {}%", &[&new.0.to_string()]) } else { trf("On battery, {}%", &[&new.0.to_string()]) };
            self.flash(Hud::Note(crate::icons::BOLT, t, if new.1 { GREEN } else { WHITE }), 2400);
        } else if !new.1 && (low(20) || low(10)) {
            self.flash(Hud::Note(crate::icons::BOLT, trf("Battery low, {}%", &[&new.0.to_string()]), RED), 4000);
        }
    }

    pub fn nudge_discord(&self) {
        if matches!(self.link, Link::Waiting) {
            self.discord.send(discord::Cmd::Nudge);
        }
    }

    pub fn theme(&self) -> u8 {
        match self.cfg.get("theme") {
            Some("glass") => 1,
            Some("liquid") => 2,
            _ => 0,
        }
    }

    /// Works out the material again after a change in the settings.
    pub fn set_look(&mut self) {
        self.look = match self.theme() {
            1 if self.transparency => Look::Glass,
            2 if self.transparency => Look::Liquid { x: 0.0, y: 0.0, on: 0.0 },
            _ => Look::Black,
        };
        self.dirty = true;
    }

    // ---- input ---------------------------------------------------------------

    fn zone_at(&self, x: f32, y: f32) -> Option<Act> {
        self.zones.iter().rev().find(|z| z.0.contains(x, y)).map(|z| z.1)
    }

    fn zone_of(&self, a: Act) -> Option<Rect> {
        self.zones.iter().find(|z| z.1 == a).map(|z| z.0)
    }

    /// `moved` is false when the window changed under a pointer that stayed where it was.
    pub fn mouse_move(&mut self, x: f32, y: f32, moved: bool) {
        self.mouse = (x, y);
        let first = !std::mem::replace(&mut self.inside, true);
        self.leave_at = None;
        if first {
            let wait = if self.scene == Scene::Tucked { 130 } else { 240 };
            self.enter_at = Some(Instant::now() + Duration::from_millis(wait));
            self.dirty = true;
        }
        if let Some(a @ (Act::Volume | Act::Seek)) = self.down {
            self.slide(a, x);
            return;
        }
        if matches!(self.look, Look::Liquid { .. }) && moved && self.lit_at.elapsed() > Duration::from_millis(15) {
            self.lit_at = Instant::now();
            self.dirty = true;
        }
        let hot = self.zone_at(x, y);
        if hot != self.hot {
            self.hot = hot;
            self.dirty = true;
        }
        // Results showing up under a resting pointer must not change what Enter opens.
        if let Some(Act::Row(i)) = hot
            && moved
            && self.sel != i
        {
            self.sel = i;
            self.confirm = false;
            self.dirty = true;
        }
    }

    pub fn mouse_leave(&mut self) {
        self.inside = false;
        self.hot = None;
        self.enter_at = None;
        let ms = match self.view {
            View::Settings => 6000,
            View::Panel => 650,
            _ => 450,
        };
        self.leave_at = Some(Instant::now() + Duration::from_millis(ms));
        self.dirty = true;
    }

    pub fn mouse_down(&mut self, x: f32, y: f32) {
        self.down = self.zone_at(x, y);
        self.dirty = true;
        if let Some(a @ (Act::Volume | Act::Seek)) = self.down {
            self.slide(a, x);
        }
    }

    /// The press turned into a drag of the whole island.
    pub fn cancel_press(&mut self) {
        self.down = None;
        self.dirty = true;
    }

    pub fn mouse_up(&mut self, x: f32, y: f32) {
        let Some(d) = self.down.take() else { return };
        self.dirty = true;
        match d {
            Act::Seek => {
                if let Some(t) = &self.track {
                    let p = self.drag_val as f64 * t.dur;
                    self.head = Playhead { pos: p, at: Instant::now() };
                    let _ = self.media.send(media::Cmd::Seek(p));
                }
            }
            Act::Volume => {}
            a if self.zone_at(x, y) == Some(a) => self.act(a),
            _ => {}
        }
    }

    fn slide(&mut self, a: Act, x: f32) {
        let Some(z) = self.zone_of(a) else { return };
        self.drag_val = ((x - z.x) / z.w).clamp(0.0, 1.0);
        // Songs run from left to right everywhere, other sliders follow the language.
        if a == Act::Volume && arabic() {
            self.drag_val = 1.0 - self.drag_val;
        }
        self.dirty = true;
        if a == Act::Volume {
            self.vol = self.drag_val;
            self.vol_muted = false;
            if let Some(a) = &self.audio {
                a.set_volume(self.drag_val);
            }
        }
    }

    pub fn wheel(&mut self, notches: f32) {
        self.dirty = true;
        if self.view == View::Search {
            self.move_sel(if notches < 0.0 { 1 } else { -1 });
            return;
        }
        let v = ((self.vol + notches * 0.02) * 100.0).round() / 100.0;
        self.vol = v.clamp(0.0, 1.0);
        self.vol_muted = false;
        if let Some(a) = &self.audio {
            a.set_volume(self.vol);
        }
        self.flash(Hud::Volume, 1200);
    }

    fn move_sel(&mut self, d: i32) {
        let n = self.hits.len() as i32;
        if n > 0 {
            self.sel = (self.sel as i32 + d).rem_euclid(n) as usize;
            self.confirm = false;
        }
    }

    pub fn hotkey(&mut self, id: usize) {
        self.dirty = true;
        match id {
            1 if self.view == View::Search => self.show(View::Compact),
            1 => self.show(View::Search),
            2 => self.act(Act::Mic),
            3 if self.view == View::Compact => self.show(View::Panel),
            3 => self.show(View::Compact),
            4 => self.act(Act::Toggle),
            5 => self.set_quiet(if self.quiet.is_some() { 0 } else { 60 }),
            _ => {}
        }
    }

    pub fn typed(&mut self, c: char) {
        self.typed_at = Instant::now();
        if c.is_control() {
            return;
        }
        self.dirty = true;
        self.tick_at = Instant::now();
        match self.view {
            View::Search => {
                self.query.insert(c.encode_utf8(&mut [0; 4]));
                self.ask();
            }
            View::Link => self.fields[self.field].insert(c.encode_utf8(&mut [0; 4])),
            _ => {}
        }
    }

    pub fn key(&mut self, vk: u16, ctrl: bool, shift: bool) {
        let hwnd = self.hwnd;
        self.dirty = true;
        self.tick_at = Instant::now();
        const ESC: u16 = 27;
        if vk == ESC {
            match self.view {
                View::Search if !self.query.s.is_empty() => {
                    self.query = Edit::default();
                    self.ask();
                }
                View::Link => self.show(View::Settings),
                _ => self.show(View::Compact),
            }
            return;
        }
        let search = self.view == View::Search;
        if !search && self.view != View::Link {
            return;
        }
        if search {
            match vk {
                40 => return self.move_sel(1),
                38 => return self.move_sel(-1),
                9 => return self.move_sel(if shift { -1 } else { 1 }),
                13 => return self.launch(self.sel, ctrl, shift),
                _ => {}
            }
        } else {
            match vk {
                9 | 38 | 40 => {
                    self.field = 1 - self.field;
                    return;
                }
                13 => return self.act(Act::Connect),
                _ => {}
            }
        }
        let copy_hit = search && ctrl && vk == b'C' as u16 && !self.query.all;
        if copy_hit {
            if let Some(h) = self.hits.get(self.sel) {
                sys::set_clip_text(hwnd, if h.kind == Kind::Calc { &h.title } else { &h.target });
                self.show(View::Compact);
                self.flash(Hud::Note(crate::icons::CHECK, tr("Copied").into(), WHITE), 1100);
            }
            return;
        }
        self.typed_at = Instant::now();
        let secret = !search && self.field == 1;
        let e = if search { &mut self.query } else { &mut self.fields[self.field] };
        let changed = match (ctrl, vk) {
            (true, 65) => {
                e.all = !e.s.is_empty();
                false
            }
            (true, 67 | 88) if e.all && !secret => {
                sys::set_clip_text(hwnd, &e.s);
                if vk == 88 { e.key(8, false) } else { false }
            }
            (true, 86) => {
                if let Some(t) = sys::clip_text(hwnd) {
                    e.insert(t.trim());
                }
                true
            }
            _ => e.key(vk, ctrl),
        };
        if changed && search {
            self.ask();
        }
    }

    /// Starts dragging a file out of the shelf when the pointer left the icon.
    pub fn drag_started(&mut self) -> bool {
        if let Some(Act::File(i)) = self.down {
            self.down = None;
            if let Some(f) = self.shelf.get(i) {
                self.wants.drag_out = Some(vec![f.0.clone()]);
                return true;
            }
        }
        false
    }

    fn launch(&mut self, i: usize, ctrl: bool, shift: bool) {
        let Some(h) = self.hits.get(i).cloned() else { return };
        if h.kind == Kind::Command && h.target.starts_with('!') && !self.confirm {
            self.confirm = true;
            return;
        }
        if h.target == "weather?" {
            return;
        }
        let t = h.target.clone();
        // Search takes the focus with it when it closes, except to what it opened.
        self.show(View::Compact);
        self.wants.focus = None;
        let bump = match h.kind {
            Kind::App | Kind::File | Kind::Folder | Kind::Setting => true,
            Kind::Command => !t.starts_with('!') && !t.starts_with("weather"),
            _ => false,
        };
        let key = t.clone();
        match h.kind {
            Kind::App => aside(move || {
                Usage::bump(&key);
                sys::open(&format!("shell:AppsFolder\\{t}"), "", ctrl && shift)
            }),
            Kind::File | Kind::Folder => aside(move || {
                Usage::bump(&key);
                if ctrl && !shift { sys::reveal(&t) } else { sys::open(&t, "", ctrl && shift) }
            }),
            Kind::Setting => aside(move || {
                Usage::bump(&key);
                sys::open(&t, "", false)
            }),
            Kind::Window => self.wants.switch_to = t.parse().ok(),
            Kind::Web => {
                let base = self.cfg.get("web_search").unwrap_or("https://www.google.com/search?q=%s").to_owned();
                aside(move || sys::open(&base.replace("%s", &sys::url_encode(&t)), "", false))
            }
            Kind::Calc => {
                sys::set_clip_text(self.hwnd, &t);
                self.wants.focus = Some(false);
                self.flash(Hud::Note(crate::icons::CHECK, trf("{} copied", &[&t]), WHITE), 1300);
            }
            Kind::Timer => {
                self.wants.focus = Some(false);
                self.start_timer(t.parse().unwrap_or(300));
            }
            Kind::Command => {
                self.wants.focus = Some(false);
                if bump {
                    aside(move || Usage::bump(&key));
                }
                self.command(&t);
            }
        }
    }

    fn command(&mut self, id: &str) {
        use windows::Win32::System::Power::SetSuspendState;
        use windows::Win32::System::Shutdown::LockWorkStation;
        use windows::Win32::UI::Shell::*;
        let shutdown = |a: &'static str| {
            aside(move || {
                let sys32 = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into());
                sys::open(&format!("{sys32}\\System32\\shutdown.exe"), a, false)
            })
        };
        match id {
            "lock" => unsafe {
                let _ = LockWorkStation();
            },
            "!sleep" => aside(|| unsafe {
                let _ = SetSuspendState(false, false, false);
            }),
            "!restart" => shutdown("/r /t 0"),
            "!shutdown" => shutdown("/s /t 0"),
            "!signout" => shutdown("/l"),
            "!bin" => aside(|| unsafe {
                let _ = SHEmptyRecycleBinW(None, None, SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI);
            }),
            "mic" => self.act(Act::Mic),
            "mute" => self.act(Act::Speaker),
            "awake" => self.act(Act::Awake),
            "quiet" => self.set_quiet(if self.quiet.is_some() { 0 } else { 60 }),
            "settings" => self.show(View::Settings),
            _ => {
                if let Some(p) = id.strip_prefix("weather:") {
                    self.set_weather(p);
                }
            }
        }
    }

    pub fn start_timer(&mut self, secs: u64) {
        let d = Duration::from_secs(secs);
        self.timer = Some(Timer { total: d, end: Instant::now() + d, paused: None });
        let t = trf("Timer set for {}", &[&clock(secs)]);
        self.flash(Hud::Note(crate::icons::TIMER, t, AMBER), 1300);
    }

    pub fn act(&mut self, a: Act) {
        self.dirty = true;
        match a {
            Act::Body => match self.view {
                View::Compact => {
                    let up = matches!(self.hud, Some((Hud::TimeUp, _)));
                    self.hud = None;
                    if !up {
                        self.show(View::Panel);
                    }
                }
                View::Panel => self.show(View::Compact),
                _ => {}
            },
            Act::Toggle => {
                // Shown at once, corrected by the player a moment later.
                if let Some(t) = &mut self.track {
                    self.head = Playhead { pos: self.head.now(t), at: Instant::now() };
                    t.playing = !t.playing;
                    if !t.playing {
                        self.quiet_since = Instant::now();
                    }
                }
                let _ = self.media.send(media::Cmd::Toggle);
            }
            Act::Next => drop(self.media.send(media::Cmd::Next)),
            Act::Prev => drop(self.media.send(media::Cmd::Prev)),
            Act::Player => {
                if let Some(app) = self.track.as_ref().map(|t| t.app.clone()).filter(|a| !a.is_empty()) {
                    self.show(View::Compact);
                    aside(move || sys::open(&format!("shell:AppsFolder\\{app}"), "", false));
                }
            }
            Act::Speaker => {
                if let Some(x) = &self.audio {
                    x.toggle_mute();
                    self.vol_muted = x.volume().1;
                    self.flash(Hud::Volume, 1200);
                }
            }
            Act::Mic => {
                if let Some(c) = &self.call {
                    self.discord.send(discord::Cmd::Mute(!c.muted));
                } else if let Some(x) = &self.audio {
                    if x.has_mic() {
                        x.set_mic_muted(!self.mic_muted);
                    } else {
                        self.flash(Hud::Note(crate::icons::MIC_OFF, tr("No microphone found").into(), WHITE), 1500);
                    }
                }
            }
            Act::Deafen => {
                if let Some(c) = &self.call {
                    self.discord.send(discord::Cmd::Deafen(!c.deaf));
                }
            }
            Act::Leave => self.discord.send(discord::Cmd::Leave),
            Act::IgnoreMic => {
                if let Some(t) = self.talk() {
                    let old = self.cfg.get("ignore_mic").unwrap_or("").to_owned();
                    self.cfg.set("ignore_mic", if old.is_empty() { t.title } else { format!("{old},{}", t.title) });
                }
            }
            Act::Awake => {
                use windows::Win32::System::Power::*;
                self.awake = !self.awake;
                let f = if self.awake {
                    ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                } else {
                    ES_CONTINUOUS
                };
                unsafe { SetThreadExecutionState(f) };
                let t = if self.awake { tr("Keeping the PC awake") } else { tr("Normal sleep") };
                self.flash(Hud::Note(crate::icons::CUP, t.into(), AMBER), 1300);
            }
            Act::NewTimer => self.start_timer(5 * 60),
            Act::TimerPlus => {
                if let Some(t) = &mut self.timer {
                    let m = Duration::from_secs(60);
                    t.total += m;
                    t.end += m;
                    t.paused = t.paused.map(|p| p + m);
                }
            }
            Act::TimerPause => {
                let now = Instant::now();
                if let Some(t) = &mut self.timer {
                    match t.paused.take() {
                        Some(p) => t.end = now + p,
                        None => t.paused = Some(t.end.saturating_duration_since(now)),
                    }
                }
            }
            Act::TimerStop => self.timer = None,
            Act::Search => self.show(View::Search),
            Act::Settings => self.show(View::Settings),
            Act::Back => self.show(if self.view == View::Link { View::Settings } else { View::Panel }),
            Act::File(i) => {
                if let Some(f) = self.shelf.get(i) {
                    let p = f.0.display().to_string();
                    aside(move || sys::open(&p, "", false));
                }
            }
            Act::ShelfClear => self.shelf = vec![],
            Act::Row(i) => {
                self.sel = i;
                self.launch(i, false, false);
            }
            Act::Opt("autostart") => sys::set_autostart(!sys::autostart()),
            Act::Opt(k) => {
                let on = !self.cfg.on(k, crate::view::default_of(k));
                self.cfg.set(k, if on { "on" } else { "off" });
                if k == "lyrics" {
                    self.want_lyrics();
                }
            }
            Act::Theme(i) => {
                self.cfg.set("theme", ["black", "glass", "liquid"][i as usize]);
                self.set_look();
                if i > 0 && !self.transparency {
                    aside(|| sys::open("ms-settings:colors", "", false));
                }
            }
            Act::LinkPage => self.show(View::Link),
            Act::Portal => aside(|| sys::open("https://discord.com/developers/applications", "", false)),
            Act::Field(i) => self.field = i,
            Act::Connect => {
                let id: String = self.fields[0].s.chars().filter(|c| c.is_ascii_digit()).collect();
                let secret = match self.fields[1].s.trim() {
                    "" => self.cfg.secret("discord_secret").unwrap_or_default(),
                    s => s.to_owned(),
                };
                if id.len() < 15 {
                    self.link = Link::Failed(tr("Paste the application ID first").into());
                } else if secret.is_empty() {
                    self.link = Link::Failed(tr("Paste the client secret too").into());
                } else {
                    self.cfg.set("discord_id", &id);
                    self.cfg.set_secret("discord_secret", &secret);
                    self.fields[1] = Edit::default();
                    self.link = Link::Asking;
                    let creds = discord::Creds { id, secret, ..Default::default() };
                    self.discord.send(discord::Cmd::Connect { creds, ask: true });
                }
            }
            Act::Unlink => {
                for k in ["discord_id", "discord_secret"] {
                    self.cfg.unset(k);
                }
                let _ = std::fs::remove_file(sys::data_dir().join("discord.txt"));
                self.fields = Default::default();
                self.discord.send(discord::Cmd::Forget);
            }
            Act::Reindex => {
                self.indexed = false;
                search::rebuild();
            }
            Act::Weather => {
                self.show(View::Search);
                self.query.insert("weather ");
                self.ask();
            }
            Act::Update => match &self.update {
                Update::Checking => {}
                Update::New(_) => aside(|| sys::open(online::RELEASES, "", false)),
                _ => {
                    self.update = Update::Checking;
                    aside(|| post(Ev::Update(online::update())));
                }
            },
            Act::MsgDrop => drop(self.messages.pop()),
            Act::Quit => self.wants.quit = true,
            Act::Volume | Act::Seek | Act::Sel => {}
        }
    }

    /// Frees what the last frames did not use. Called when motion ends.
    pub fn trim(&mut self) {
        self.text.trim();
        self.fitted.retain(|_, f| std::mem::take(&mut f.2));
        if self.icons.len() > 48 {
            self.icons = HashMap::new();
        }
        if self.view == View::Compact {
            self.ease.retain(|_, s| s.1);
            self.ease.shrink_to_fit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing() {
        let mut e = Edit::default();
        e.insert("hello سلام");
        assert!(e.key(8, false));
        assert_eq!(e.s, "hello سلا");
        assert!(e.key(8, true));
        assert_eq!(e.s, "hello ");
        e.key(36, false);
        e.insert("a\u{7}b");
        assert_eq!((e.s.as_str(), e.at), ("abhello ", 2));
        e.key(46, false);
        assert_eq!(e.s, "abello ");
        e.all = true;
        e.insert("x");
        assert_eq!((e.s.as_str(), e.at), ("x", 1));
        e.key(37, false);
        e.key(37, false);
        assert!(!e.key(8, false));
        // Arabic: left goes on, right goes back.
        let mut a = Edit::default();
        a.insert("طقس الرياض");
        a.key(39, true);
        assert_eq!(&a.s[a.at..], "الرياض");
        a.key(37, true);
        assert_eq!(a.at, a.s.len());
        e.insert(&"y".repeat(5000));
        assert!(e.s.len() < 1024);
    }

    #[test]
    fn durations() {
        assert_eq!((clock(5), clock(65), clock(3661)), ("0:05".into(), "1:05".into(), "1:01:01".into()));
    }
}
