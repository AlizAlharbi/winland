//! Developer tool: renders scenes with sample data to raw image files.
//! Built only with `--features preview`.

use crate::app::*;
use crate::event::*;
use crate::gfx::*;
use crate::lang::{tr, trf};
use crate::search::{Hit, Kind};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

fn cover(a: Rgb, b: Rgb, d: Rgb) -> Image {
    // An invented record sleeve: a sun over water.
    let n = 192;
    let mut px = vec![0u32; n * n];
    for y in 0..n {
        for x in 0..n {
            let (u, v) = (x as f32 / n as f32, y as f32 / n as f32);
            let mut c = a.mix(b, v);
            let r = ((u - 0.5).powi(2) + (v - 0.46).powi(2)).sqrt();
            if r < 0.24 && !(v > 0.5 && ((v * 34.0) as i32 % 2 == 0)) {
                c = d;
            }
            px[y * n + x] = 0xFF000000 | (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32;
        }
    }
    Image { w: n as i32, h: n as i32, px }
}

fn save(dir: &str, name: &str, app: &mut App, s: f32) {
    let (w, h, body) = app.bounds(s);
    let mut px = vec![0u32; (w * h) as usize];
    app.draw(&mut Canvas::new(&mut px, w as usize, w, h, s), body);
    // Straight alpha for the converter.
    let mut out = vec![];
    for p in px {
        let a = p >> 24;
        let f = |v: u32| if a == 0 { 0 } else { ((v & 255) * 255 / a).min(255) as u8 };
        out.extend([f(p >> 16), f(p >> 8), f(p), a as u8]);
    }
    std::fs::write(format!("{dir}/{name}_{w}x{h}.rgba"), out).unwrap();
}

/// Sample text in the language on screen.
fn pick(en: &str, ar: &str) -> String {
    if crate::lang::arabic() { ar } else { en }.into()
}

fn track() -> Option<Track> {
    Some(Track {
        app: "Spotify".into(),
        title: pick("Night Tide", "موج الليل"),
        artist: pick("The Paper Lanterns", "فوانيس الورق"),
        playing: true,
        can_next: true,
        can_prev: true,
        can_seek: true,
        dur: 227.0,
        pos: 74.0,
    })
}

fn sleeve() -> Image {
    cover(Rgb(255, 122, 89), Rgb(74, 32, 110), Rgb(255, 226, 150))
}

fn call() -> Option<Call> {
    let p = |id: &str, name: &str, speaking, muted| Peer {
        id: id.into(),
        name: name.into(),
        speaking,
        muted,
        ..Default::default()
    };
    Some(Call {
        channel: pick("Late night lobby", "سهرة الليل"),
        me: "3".into(),
        peers: vec![p("11", &pick("Noura", "نورة"), true, false), p("24", &pick("Sam", "سالم"), false, true), p("3", &pick("Alex", "ليان"), false, false)],
        ..Default::default()
    })
}

fn hit(kind: Kind, t: &str, sub: &str, target: &str) -> Hit {
    Hit { kind, title: t.into(), sub: sub.into(), target: target.into(), score: 0 }
}

/// Invented files, so no picture ever shows a real one.
fn results(q: &str) -> Vec<Hit> {
    vec![
        hit(Kind::File, "Invoice March.pdf", "C:\\Demo\\Invoices", "C:\\a"),
        hit(Kind::Folder, "Invoices 2026", "C:\\Demo", "C:\\b"),
        hit(Kind::File, "invoice-template.docx", "C:\\Demo\\Templates", "C:\\c"),
        hit(Kind::Web, &trf("Search the web for \u{201c}{}\u{201d}", &[q]), tr("Browser"), q),
    ]
}

/// The demo on the project page, 25 frames a second in real time.
fn film(a: &mut App, dir: &str, s: f32) {
    const FRAME: Duration = Duration::from_millis(40);
    let start = Instant::now();
    for i in 0..455u32 {
        let t = i * 40;
        match t {
            1000 => {
                a.event(Ev::Track(track()));
                a.event(Ev::Cover(Some(sleeve())));
            }
            3000 => a.hud = None,
            4200 => a.show(View::Panel),
            6400 => a.show(View::Compact),
            7000 => a.event(Ev::Call(call())),
            8800 => a.show(View::Panel),
            11200 => a.show(View::Compact),
            11800 => (a.view, a.sel) = (View::Search, 0),
            15000 => {
                a.query = Default::default();
                a.hits = vec![];
            }
            16800 => a.show(View::Compact),
            17200 => {
                a.event(Ev::Call(None));
                a.event(Ev::Track(None));
            }
            _ => {}
        }
        for (at, q) in [(12400, "invo"), (15200, "18% of 240")] {
            if let Some(n) = t.checked_sub(at).map(|t| t as usize / 80)
                && t % 80 == 0
                && let Some(c) = q.chars().nth(n)
            {
                a.query.insert(&c.to_string());
                let q = a.query.s.clone();
                a.hits = match q.as_str() {
                    "18% of 240" => vec![hit(Kind::Calc, "43.2", tr("Press Enter to copy"), "43.2")],
                    q if q.starts_with('i') => results(q),
                    _ => vec![],
                };
            }
        }
        if let Some(c) = &mut a.call {
            c.peers[0].speaking = t / 1100 % 2 == 0;
            c.peers[2].speaking = t / 1100 % 2 == 1;
        }
        let ms = t as f32;
        for (k, b) in a.bars.iter_mut().enumerate() {
            let k = k as f32;
            *b = (0.62 + 0.3 * (ms / (150.0 + k * 31.0) + k * 1.9).sin() + 0.12 * (ms / 61.0 + k).sin()).clamp(0.1, 1.0);
        }
        for _ in 0..4 {
            a.retarget();
            a.step(0.01);
        }
        let (_, _, body) = a.bounds(s);
        save(dir, &format!("f{i:04}_{}_{}", (-body.w / 2.0 - body.x).round() as i32, ((a.top.v * s) - body.y).round() as i32), a, s);
        std::thread::sleep((start + FRAME * (i + 1)).saturating_duration_since(Instant::now()));
    }
    println!("film took {:?}, should be {:?}", start.elapsed(), FRAME * 455);
}

fn settle(app: &mut App) {
    app.retarget();
    while app.step(0.016) {}
    app.retarget();
}

pub fn run(dir: &str) {
    let s = std::env::var("SCALE").ok().and_then(|s| s.parse().ok()).unwrap_or(2.0);
    crate::lang::init(std::env::var("UI").ok().as_deref());
    let (media, _keep) = channel();
    let mut a = App::new(Default::default(), media, crate::discord::start(|_| ())).unwrap();
    a.text.set_scale(s);
    a.system_accent = Rgb(96, 165, 255);
    a.accent = a.system_accent;
    (a.vol, a.cpu, a.ram, a.battery) = (0.62, 0.17, 0.46, None);
    a.look = match std::env::var("LOOK").as_deref() {
        Ok("glass") => Look::Glass,
        Ok("liquid") => Look::Liquid { x: 0.0, y: 0.0, on: 0.0 },
        _ => Look::Black,
    };
    if std::env::var("FILM").is_ok() {
        settle(&mut a);
        return film(&mut a, dir, s);
    }
    let shot = |a: &mut App, n: &str| {
        a.hud = a.hud.take().map(|h| (h.0, Instant::now() + Duration::from_secs(99)));
        settle(a);
        // Twice: hover and toggle values start on their first frame.
        let _ = a.draw_probe(s);
        settle(a);
        save(dir, n, a, s);
    };
    shot(&mut a, "01-idle");
    a.show(View::Panel);
    (a.cpu, a.ram) = (0.17, 0.46);
    shot(&mut a, "02-panel-clock");
    a.show(View::Compact);
    a.event(Ev::Track(track()));
    a.event(Ev::Cover(Some(sleeve())));
    a.bars = [0.55, 0.95, 0.7, 0.4];
    shot(&mut a, "03-new-song");
    a.hud = None;
    shot(&mut a, "04-music");
    a.start_timer(272);
    a.hud = None;
    shot(&mut a, "05-music-timer");
    a.show(View::Panel);
    a.hot = Some(Act::Next);
    shot(&mut a, "06-panel-music");
    a.event(Ev::Call(call()));
    shot(&mut a, "07-panel-call");
    a.show(View::Compact);
    a.hud = None;
    shot(&mut a, "08-call-music");
    if let Some(c) = &mut a.call {
        c.muted = true;
        c.peers[0].speaking = false;
    }
    a.timer = None;
    a.track = None;
    shot(&mut a, "09-call-muted");
    a.covered = true;
    shot(&mut a, "10-tucked");
    a.covered = false;
    a.hud = Some((Hud::Volume, Instant::now()));
    shot(&mut a, "11-volume");
    a.call = None;
    a.event(Ev::Mic { muted: true });
    shot(&mut a, "12-note");
    a.hud = Some((Hud::Drop, Instant::now()));
    shot(&mut a, "13-drop");
    a.hud = None;
    a.view = View::Search;
    a.scene = Scene::Search;
    shot(&mut a, "14-search-empty");
    for ch in "invo".chars() {
        a.query.insert(&ch.to_string());
    }
    a.hits = results("invo");
    shot(&mut a, "15-search");
    a.show(View::Settings);
    shot(&mut a, "16-settings");
    a.show(View::Link);
    shot(&mut a, "17-link");

    a.show(View::Compact);
    a.weather = Some(weather());
    shot(&mut a, "18-idle-weather");
    a.show(View::Panel);
    a.told(&pick("--notify\0Backup finished\u{0}12 folders, 4.1 GB", "--notify\0اكتمل النسخ الاحتياطي\u{0}الحجم 4.1 GB"));
    a.hud = None;
    a.mic_muted = false;
    (a.cpu, a.ram) = (0.17, 0.46);
    shot(&mut a, "19-panel-weather");
    a.show(View::Compact);
    a.told(&pick("--notify\0Backup finished\u{0}12 folders, 4.1 GB", "--notify\0اكتمل النسخ الاحتياطي\u{0}الحجم 4.1 GB"));
    shot(&mut a, "20-message");
    a.messages.clear();
    a.hud = None;
    a.event(Ev::Track(track()));
    a.event(Ev::Cover(Some(sleeve())));
    a.lyrics = vec![(60.0, pick("Lanterns on the water", "فوانيس فوق الماء")), (90.0, "and the harbour asleep".into())];
    a.hud = None;
    a.show(View::Panel);
    shot(&mut a, "21-lyrics");

    a.timing(s);
}

fn weather() -> Weather {
    let d = |date: &str, sky, high, low| Day { date: date.into(), sky, high, low };
    Weather {
        place: pick("Riyadh", "الرياض"),
        temp: 21,
        sky: Sky::Clear,
        day: true,
        days: vec![d("2026-12-28", Sky::Clear, 23, 11), d("2026-12-29", Sky::Cloud, 20, 10), d("2026-12-30", Sky::Rain, 17, 9)],
    }
}

impl App {
    fn draw_probe(&mut self, s: f32) -> usize {
        let (w, h, body) = self.bounds(s);
        let mut px = vec![0u32; (w * h) as usize];
        self.draw(&mut Canvas::new(&mut px, w as usize, w, h, s), body);
        self.zones.len()
    }
    fn timing(&mut self, s: f32) {
        for (v, n) in [(View::Compact, "pill"), (View::Panel, "panel"), (View::Search, "search")] {
            self.view = v;
            self.retarget();
            while self.step(0.016) {}
            let (w, h, body) = self.bounds(s);
            let mut px = vec![0u32; (w * h) as usize];
            self.draw(&mut Canvas::new(&mut px, w as usize, w, h, s), body);
            let t = Instant::now();
            for _ in 0..200 {
                self.draw(&mut Canvas::new(&mut px, w as usize, w, h, s), body);
            }
            println!("{n}: {w}x{h} {:.3} ms per frame", t.elapsed().as_secs_f64() * 5.0);
            if let Some(r) = self.bars_rect {
                let t = Instant::now();
                for _ in 0..200 {
                    let mut c = Canvas::new(&mut px, w as usize, w, h, s);
                    c.clip = [r.x as i32, r.y as i32, (r.x + r.w) as i32, (r.y + r.h) as i32];
                    self.draw(&mut c, body);
                }
                println!("{n}: meter only {:.3} ms", t.elapsed().as_secs_f64() * 5.0);
            }
        }
    }
}
