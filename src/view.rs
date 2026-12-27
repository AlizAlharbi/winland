//! Every picture the island can show. Immediate mode: a frame is drawn from state,
//! and drawing a control is also what makes it clickable.

use crate::app::*;
use crate::event::{Link, Sky, Update};
use crate::gfx::*;
use crate::icons as ic;
use crate::lang::{arabic, tr, trf};
use crate::search::{Kind, building};
use crate::text::{Line, REG, SEMI};
use std::rc::Rc;
use std::time::Instant;

const DIM: f32 = 0.62;
const FAINT: f32 = 0.40;
const PANEL_W: f32 = 392.0;
const SEARCH_W: f32 = 560.0;
const BAR_H: f32 = 54.0;
const ROW_H: f32 = 46.0;
const BUB_R: f32 = 17.0;

const OPTIONS: &[(&str, &str, bool)] = &[
    ("autostart", "Start with Windows", false),
    ("tuck", "Tuck away over maximized windows", true),
    ("hover_open", "Open on hover", false),
    ("track_hud", "Announce new songs", true),
    ("volume_hud", "Show volume changes", true),
    ("visualizer", "Live sound bars", true),
    ("lyrics", "Synced lyrics from lrclib.net", false),
    ("show_mic_use", "Show apps using the microphone", true),
];

#[cfg(test)]
pub fn labels() -> impl Iterator<Item = &'static str> {
    OPTIONS.iter().map(|o| o.1)
}

pub fn default_of(k: &str) -> bool {
    OPTIONS.iter().find(|o| o.0 == k).is_some_and(|o| o.2)
}

/// Names of days and months follow the language on screen. The order and the calendar
/// come from the region in Windows as long as it speaks that language.
fn date_locale() -> windows::core::PCWSTR {
    use windows::core::{PCWSTR, w};
    let region = unsafe { windows::Win32::Globalization::GetUserDefaultLCID() } & 0x3FF == 1;
    match (arabic(), region) {
        (true, false) => w!("ar-AE"),
        (false, true) => w!("en-GB"),
        _ => PCWSTR::null(),
    }
}

fn local(date: bool) -> String {
    use windows::Win32::Globalization::*;
    use windows::core::{PCWSTR, w};
    let mut b = [0u16; 80];
    let n = unsafe {
        if date {
            GetDateFormatEx(date_locale(), ENUM_DATE_FORMATS_FLAGS(0), None, if arabic() { w!("dddd، d MMMM") } else { w!("dddd, d MMMM") }, Some(&mut b), PCWSTR::null())
        } else {
            GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, None, PCWSTR::null(), Some(&mut b))
        }
    };
    String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
}

fn sky_icon(s: Sky, day: bool) -> &'static str {
    match s {
        Sky::Clear if day => ic::SUN,
        Sky::Clear => ic::MOON,
        Sky::Cloud => ic::CLOUD,
        Sky::Fog => ic::FOG,
        Sky::Rain => ic::RAIN,
        Sky::Snow => ic::SNOW,
        Sky::Storm => ic::STORM,
    }
}

fn sky_color(s: Sky, day: bool) -> Rgb {
    match s {
        Sky::Clear if day => AMBER,
        Sky::Clear => Rgb(196, 206, 255),
        Sky::Rain | Sky::Storm => Rgb(122, 182, 255),
        Sky::Snow => Rgb(206, 232, 255),
        Sky::Cloud | Sky::Fog => Rgb(206, 210, 220),
    }
}

/// Bytes per second in words.
fn speed(b: f64) -> String {
    match b {
        b if b >= 1e6 => format!("{:.1} MB/s", b / 1e6),
        b => format!("{:.0} KB/s", b / 1e3),
    }
}

/// "2026-01-31" as "Sat", in the language of Windows.
fn day_name(date: &str) -> String {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::Globalization::*;
    use windows::core::{PCWSTR, w};
    let mut p = date.split('-').map(|n| n.parse::<u16>().unwrap_or(0));
    let (y, m, d) = (p.next().unwrap_or(0), p.next().unwrap_or(0), p.next().unwrap_or(0));
    let t = SYSTEMTIME { wYear: y, wMonth: m, wDay: d, ..Default::default() };
    let mut b = [0u16; 40];
    let n = unsafe {
        GetDateFormatEx(date_locale(), ENUM_DATE_FORMATS_FLAGS(0), Some(&t), w!("ddd"), Some(&mut b), PCWSTR::null())
    };
    String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
}

fn weekday() -> String {
    use windows::Win32::Globalization::*;
    use windows::core::{PCWSTR, w};
    let mut b = [0u16; 40];
    let n = unsafe {
        GetDateFormatEx(date_locale(), ENUM_DATE_FORMATS_FLAGS(0), None, w!("ddd d"), Some(&mut b), PCWSTR::null())
    };
    String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize])
}

impl App {
    // ---- building blocks -----------------------------------------------------

    /// Text with its line box centered on `cy`. Returns its width.
    fn txt(&mut self, c: &mut Canvas, s: &str, x: f32, cy: f32, size: f32, weight: u16, col: Rgb, a: f32, max: f32) -> f32 {
        let l = self.text.line(s, size, weight, max);
        c.mask(&l.mask, x + l.ox, cy - l.h / 2.0 + l.oy, col, a);
        l.w
    }

    fn txt_right(&mut self, c: &mut Canvas, s: &str, x: f32, cy: f32, size: f32, col: Rgb, a: f32) -> f32 {
        let l = self.text.line(s, size, REG, 400.0);
        c.mask(&l.mask, x - l.w + l.ox, cy - l.h / 2.0 + l.oy, col, a);
        l.w
    }

    fn txt_mid(&mut self, c: &mut Canvas, s: &str, cx: f32, cy: f32, size: f32, weight: u16, col: Rgb, a: f32) {
        let l = self.text.line(s, size, weight, 600.0);
        c.mask(&l.mask, cx - l.w / 2.0 + l.ox, cy - l.h / 2.0 + l.oy, col, a);
    }

    fn width(&mut self, s: &str, size: f32, weight: u16, max: f32) -> f32 {
        self.text.line(s, size, weight, max).w
    }

    fn ico(&mut self, c: &mut Canvas, def: &'static str, cx: f32, cy: f32, size: f32, col: Rgb, a: f32) {
        // Arrows that mean back and forward point the other way in a mirrored layout.
        let def = match def {
            ic::BACK if c.mirror.is_some() => ic::FWD,
            ic::FWD if c.mirror.is_some() => ic::BACK,
            _ => def,
        };
        let px = size * c.s;
        let k = (def.as_ptr() as usize, (px * 4.0) as u16);
        let m = self.icons.entry(k).or_insert_with(|| Rc::new(icon_mask(def, px))).clone();
        c.mask(&m, cx - size / 2.0, cy - size / 2.0, col, a);
    }

    /// Picture scaled once and then reused.
    fn pic(&mut self, c: &mut Canvas, img: &Rc<Image>, r: Rect, rad: f32, a: f32) {
        let (w, h) = ((r.w * c.s).round() as i32, (r.h * c.s).round() as i32);
        let k = (Rc::as_ptr(img) as usize, w);
        let e = self.fitted.entry(k).or_insert_with(|| (Rc::new(img.fit(w, h)), img.clone(), true));
        e.2 = true;
        c.image(&e.0.clone(), r, rad, a);
    }

    /// A value that glides towards `to`. New ones start there.
    fn glide(&mut self, a: Act, n: u8, to: f32) -> f32 {
        let e = self.ease.entry((a, n)).or_insert((Spring::new(to, 24.0, 1.0, 0.004), true));
        e.0.to = to;
        e.1 = true;
        e.0.v
    }

    fn zone(&mut self, c: &Canvas, a: Act, r: Rect) {
        // Fading scenes are not clickable.
        if c.alpha > 0.5 {
            self.zones.push((c.dev(r), a));
        }
    }

    fn hover(&mut self, a: Act) -> f32 {
        let on = self.hot == Some(a);
        self.glide(a, 0, on as u8 as f32)
    }

    fn press(&mut self, a: Act) -> f32 {
        let on = self.down == Some(a) && self.hot == Some(a);
        1.0 - 0.1 * self.glide(a, 1, on as u8 as f32)
    }

    fn btn(&mut self, c: &mut Canvas, a: Act, def: &'static str, cx: f32, cy: f32, r: f32, size: f32, col: Rgb) {
        self.zone(c, a, Rect::new(cx - r, cy - r, r * 2.0, r * 2.0));
        let (h, p) = (self.hover(a), self.press(a));
        c.circle(cx, cy, r * p, WHITE, 0.10 * h);
        self.ico(c, def, cx, cy, size * p, col, 0.78 + 0.22 * h);
    }

    /// Round button with a solid tint, for states that matter.
    fn chip(&mut self, c: &mut Canvas, a: Act, def: &'static str, cx: f32, cy: f32, r: f32, tint: Option<Rgb>) {
        self.zone(c, a, Rect::new(cx - r, cy - r, r * 2.0, r * 2.0));
        let (h, p) = (self.hover(a), self.press(a));
        let on = self.glide(a, 2, tint.is_some() as u8 as f32);
        c.circle(cx, cy, r * p, WHITE, (0.09 + 0.07 * h) * (1.0 - on));
        let t = tint.unwrap_or(RED);
        c.circle(cx, cy, r * p, t, (0.20 + 0.08 * h) * on);
        self.ico(c, def, cx, cy, r * 1.12 * p, tint.unwrap_or(WHITE), 0.92);
    }

    fn slider(&mut self, c: &mut Canvas, a: Act, x: f32, cy: f32, w: f32, v: f32, col: Rgb) {
        self.zone(c, a, Rect::new(x, cy - 11.0, w, 22.0));
        let held = self.down == Some(a);
        let on = self.hot == Some(a) || held;
        let g = self.glide(a, 0, on as u8 as f32);
        let h = 4.0 + 2.0 * g;
        c.rrect(Rect::new(x, cy - h / 2.0, w, h), h / 2.0, WHITE, 0.17);
        let f = (w * v.clamp(0.0, 1.0)).max(h);
        c.rrect(Rect::new(x, cy - h / 2.0, f, h), h / 2.0, col, 0.95);
        c.circle(x + f.min(w) - h / 2.0, cy, 6.0 * g, WHITE, g);
    }

    fn sound_bars(&mut self, c: &mut Canvas, x: f32, cy: f32, max: f32, col: Rgb) {
        self.bars_rect = Some(c.dev(Rect::new(x - 1.0, cy - max / 2.0 - 1.0, 20.0, max + 2.0)));
        for i in 0..4 {
            let h = 3.0 + (max - 3.0) * self.bars[i];
            c.rrect(Rect::new(x + i as f32 * 5.0, cy - h / 2.0, 3.0, h), 1.5, col, 0.95);
        }
    }

    fn art(&mut self, c: &mut Canvas, r: Rect, rad: f32) {
        if self.flying {
            return;
        }
        match self.cover.clone() {
            Some(i) => self.pic(c, &i, r, rad, 1.0),
            None => {
                c.rrect(r, rad, self.accent.mix(BODY, 0.72), 1.0);
                // A record: honest placeholder, still about music.
                let (x, y, k) = (r.cx(), r.cy(), r.w * 0.5);
                c.ring(x, y, k * 0.56, k * 0.10, 1.0, self.accent, 0.8);
                c.circle(x, y, k * 0.18, self.accent, 0.9);
            }
        }
    }

    fn avatar(&mut self, c: &mut Canvas, i: usize, cx: f32, cy: f32, r: f32) {
        let Some(p) = self.call.as_ref().and_then(|c| c.peers.get(i)).cloned() else { return };
        // Cut a gap so overlapping faces stay separate.
        c.circle(cx, cy, r + 2.0, BODY, 1.0);
        match self.avatars.get(&p.id).cloned() {
            Some(img) => self.pic(c, &img, Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), r, if p.muted { 0.6 } else { 1.0 }),
            None => {
                const TINTS: [Rgb; 5] = [Rgb(108, 132, 255), Rgb(232, 121, 168), Rgb(82, 186, 196), Rgb(214, 158, 84), Rgb(150, 122, 228)];
                let k = p.id.bytes().fold(0usize, |a, b| a * 31 % 9973 + b as usize) % 5;
                c.circle(cx, cy, r, TINTS[k].mix(BODY, 0.35), 1.0);
                let first: String = p.name.chars().find(|c| c.is_alphanumeric()).into_iter().flat_map(|c| c.to_uppercase()).collect();
                self.txt_mid(c, &first, cx, cy, r * 1.0, SEMI, WHITE, 0.95);
            }
        }
        if p.speaking {
            c.ring(cx, cy, r + 0.6, 2.0, 1.0, GREEN, 1.0);
        }
    }

    // ---- sizes ---------------------------------------------------------------

    /// Where a scene keeps the album cover, and its corner radius.
    fn art_place(&self, s: Scene) -> Option<(Rect, f32)> {
        match s {
            Scene::Music => Some((Rect::new(6.0, 6.0, 23.0, 23.0), 11.5)),
            Scene::Track => Some((Rect::new(10.0, 10.0, 42.0, 42.0), 11.0)),
            Scene::Panel if self.panel_parts()[0] > 120.0 => Some((Rect::new(16.0, 16.0, 66.0, 66.0), 15.0)),
            _ => None,
        }
    }

    fn title(&self) -> (String, String) {
        self.track.as_ref().map(|t| (t.title.clone(), t.artist.clone())).unwrap_or_default()
    }

    /// Heights: song or clock, message, weather, talk, timer, shelf.
    fn panel_parts(&self) -> [f32; 6] {
        let music = self.track.as_ref().is_some_and(|t| !t.title.is_empty());
        let words = if self.lyrics.is_empty() { 0.0 } else { 30.0 };
        [
            if music { 170.0 + words } else { 116.0 },
            if self.messages.is_empty() { 0.0 } else { 60.0 },
            if self.weather.is_some() && !self.music() { 76.0 } else { 0.0 },
            if self.talk().is_some() { 68.0 } else { 0.0 },
            if self.timer.is_some() { 56.0 } else { 0.0 },
            if self.shelf.is_empty() { 0.0 } else { 68.0 },
        ]
    }

    /// Width, height and corner radius of the body for a scene.
    pub fn size(&mut self, s: Scene) -> (f32, f32, f32) {
        match s {
            Scene::Tucked => (132.0, 6.0, 3.0),
            Scene::Idle => {
                let w = self.width(&local(false), 13.0, SEMI, 200.0) + self.width(&weekday(), 13.0, REG, 200.0);
                let t = self.weather.as_ref().map(|w| format!("{}\u{b0}", w.temp));
                let extra = t.map_or(0.0, |t| self.width(&t, 13.0, SEMI, 60.0) + 28.0) + if self.quiet.is_some() { 20.0 } else { 0.0 };
                (w + 38.0 + extra, 32.0, 16.0)
            }
            Scene::Music => {
                let w = self.width(&self.title().0, 13.0, SEMI, 170.0);
                (6.0 + 23.0 + 10.0 + w + 13.0 + 18.0 + 13.0, 35.0, 17.5)
            }
            Scene::Talk => (244.0, 38.0, 19.0),
            Scene::Timer => (112.0, 34.0, 17.0),
            Scene::Volume => (238.0, 38.0, 19.0),
            Scene::Track => {
                let (t, a) = self.title();
                let w = self.width(&t, 14.0, SEMI, 250.0).max(self.width(&a, 12.0, REG, 250.0));
                (10.0 + 42.0 + 12.0 + w.max(90.0) + 16.0 + 18.0 + 18.0, 62.0, 26.0)
            }
            Scene::Note => {
                let t = self.note_text();
                (self.width(&t.1, 13.0, SEMI, 320.0) + 56.0, 38.0, 19.0)
            }
            Scene::Message => {
                let Hud::Message(a, b) = self.note.clone() else { return (120.0, 38.0, 19.0) };
                let w = self.width(&a, 13.5, SEMI, 320.0).max(self.width(&b, 12.5, REG, 320.0));
                (54.0 + w.max(80.0) + 22.0, if b.is_empty() { 42.0 } else { 58.0 }, 24.0)
            }
            Scene::Drop => (250.0, 84.0, 30.0),
            Scene::Panel => {
                let p = self.panel_parts();
                (PANEL_W, p.iter().sum::<f32>() + 62.0, 32.0)
            }
            Scene::Search => {
                let n = self.hits.len() as f32;
                let extra = if n > 0.0 { n * ROW_H + 38.0 } else { 30.0 };
                (SEARCH_W, BAR_H + extra, 27.0)
            }
            Scene::Settings => (PANEL_W, 56.0 + OPTIONS.len() as f32 * 38.0 + 38.0 * 5.0 + 44.0, 30.0),
            Scene::Link => (PANEL_W + 28.0, 352.0, 30.0),
        }
    }

    fn note_text(&self) -> (&'static str, String, Rgb) {
        match &self.note {
            Hud::Note(i, t, c) => (i, t.clone(), *c),
            _ => (ic::TIMER, tr("Time\u{2019}s up").into(), AMBER),
        }
    }

    // ---- frame ---------------------------------------------------------------

    /// Canvas size in device pixels for this frame, and the body's place in it.
    pub fn bounds(&self, s: f32) -> (i32, i32, Rect) {
        let (w, h) = (self.w.v.max(4.0), self.h.v.max(2.0));
        let ext = self.bub.v.max(0.0) * (BUB_R * 2.0 + 8.0);
        let body = Rect::new(MARGIN * s, MARGIN * s, w * s, h * s);
        (((w + ext + MARGIN * 2.0) * s).ceil() as i32, ((h + MARGIN * 2.0) * s).ceil() as i32, body)
    }

    /// Canvas size once the current motion has ended.
    pub fn room(&self, s: f32) -> (i32, i32) {
        let ext = self.bub.to.max(0.0) * (BUB_R * 2.0 + 8.0);
        (((self.w.to + ext + MARGIN * 2.0) * s).ceil() as i32, ((self.h.to + MARGIN * 2.0) * s).ceil() as i32)
    }

    pub fn draw(&mut self, c: &mut Canvas, body: Rect) {
        self.text.begin_frame();
        self.zones.clear();
        self.bars_rect = None;
        self.ease.values_mut().for_each(|e| e.1 = false);
        let (light, inside) = (self.glide(Act::Body, 9, self.inside as u8 as f32), self.mouse);
        c.look = match self.look {
            Look::Liquid { .. } => Look::Liquid { x: inside.0, y: inside.1, on: light },
            l => l,
        };
        c.clear(BODY);
        self.zones.push((body, Act::Body));

        let t = self.xf.v;
        let scenes = [(self.prev, 1.0 - t * 2.6, -5.0 * t), (Some(self.scene), (t - 0.22) / 0.78, 7.0 * (1.0 - t))];
        let ends = [self.prev.and_then(|s| self.art_place(s)), self.art_place(self.scene)];
        self.flying = ends[0].is_some() && ends[1].is_some() && self.cover.is_some() && !self.xf.done();
        let mut path = [Rect::default(); 2];
        for (k, (s, a, dy)) in scenes.into_iter().enumerate() {
            let Some(s) = s else { continue };
            c.alpha = a.clamp(0.0, 1.0);
            if c.alpha <= 0.0 && !self.flying {
                continue;
            }
            let (sw, sh, _) = self.size(s);
            c.ox = body.cx() - sw * c.s / 2.0;
            // Small scenes stay centered, tall ones hang from the top edge.
            let slack = if sh < 70.0 { (body.h - sh * c.s) / 2.0 } else { 0.0 };
            c.oy = body.y + slack.min(8.0 * c.s) + dy * c.s;
            if self.xf.done() {
                c.ox = c.ox.round();
                c.oy = c.oy.round();
            }
            // Arabic reads from right to left, and so does the whole layout.
            c.mirror = (arabic() && s != Scene::Tucked).then_some(sw);
            if let Some((r, _)) = ends[k] {
                path[k] = c.dev(r);
            }
            if c.alpha <= 0.0 {
                continue;
            }
            match s {
                Scene::Tucked => self.tucked(c),
                Scene::Idle => self.idle(c),
                Scene::Music => self.music_pill(c, sw),
                Scene::Talk => self.talk_pill(c, sw),
                Scene::Timer => self.timer_pill(c),
                Scene::Volume => self.volume(c, sw),
                Scene::Track => self.new_track(c, sw),
                Scene::Note => self.note(c),
                Scene::Message => self.message(c),
                Scene::Drop => self.drop_hint(c, sw),
                Scene::Panel => self.panel(c),
                Scene::Search => self.search(c),
                Scene::Settings => self.settings(c),
                Scene::Link => self.link_page(c),
            }
        }

        c.mirror = None;

        // The cover glides from its old place to the new one instead of fading.
        if let (true, Some(img), [Some(a), Some(b)]) = (self.flying, self.cover.clone(), ends) {
            let e = t * t * (3.0 - 2.0 * t);
            let m = |a: f32, b: f32| (a + (b - a) * e) / c.s;
            (c.ox, c.oy, c.alpha) = (0.0, 0.0, 1.0);
            let r = Rect::new(m(path[0].x, path[1].x), m(path[0].y, path[1].y), m(path[0].w, path[1].w), m(path[0].h, path[1].h));
            c.image_free(&img, r, a.1 + (b.1 - a.1) * e);
        }
        self.flying = false;

        // The second activity, pinched off the pill like a drop.
        let mut bubble = None;
        if self.bub.v > 0.01 {
            let b = self.bub.v;
            let r = BUB_R * (0.55 + 0.45 * b.min(1.0)) * c.s;
            let x = body.x + body.w - r + (r * 2.0 + 7.0 * c.s) * b;
            let y = body.y + body.h.min(38.0 * c.s) / 2.0;
            c.alpha = ((b - 0.45) * 2.0).clamp(0.0, 1.0);
            (c.ox, c.oy) = (x, y);
            if b > 0.5 {
                let z = Rect::new(-BUB_R, -BUB_R, BUB_R * 2.0, BUB_R * 2.0);
                c.rrect(z.inset(-4.0), 0.0, BODY, 1.0);
                self.zone(c, Act::Body, z);
                self.bubble(c);
            }
            bubble = Some((x, y, r));
        }
        self.drop_at = bubble;
        let sq = ((self.h.v - 50.0) / 60.0).clamp(0.0, 1.0) * 0.22;
        let shadow = if self.scene == Scene::Tucked { 0.16 } else { 0.34 };
        // Liquid only while the drop forms. At rest the two are clean shapes.
        let goo = 20.0 * (1.0 - self.bub.v).clamp(0.0, 1.0).sqrt();
        c.finish(body, self.r.v * c.s, sq, bubble, goo, shadow);
    }

    fn bubble(&mut self, c: &mut Canvas) {
        let now = Instant::now();
        match self.bub_scene {
            Scene::Music => {
                self.art(c, Rect::new(-11.0, -11.0, 22.0, 22.0), 11.0);
            }
            Scene::Timer => {
                if let Some(t) = &self.timer {
                    let left = t.left(now).as_secs_f32() / t.total.as_secs_f32().max(1.0);
                    c.ring(0.0, 0.0, 9.5, 2.5, 1.0, AMBER, 0.25);
                    c.ring(0.0, 0.0, 9.5, 2.5, left.max(0.001), AMBER, 1.0);
                }
            }
            _ => {
                let muted = self.talk().is_some_and(|t| t.muted);
                self.ico(c, if muted { ic::MIC_OFF } else { ic::MIC }, 0.0, 0.0, 17.0, if muted { RED } else { GREEN }, 1.0);
            }
        }
    }

    // ---- small scenes ----------------------------------------------------------

    fn tucked(&mut self, c: &mut Canvas) {
        // The sliver still tells the essentials with a line of color.
        let now = Instant::now();
        let (v, col) = if let Some(t) = self.talk() {
            (1.0, if t.muted { RED } else { GREEN })
        } else if let Some(t) = &self.timer {
            (t.left(now).as_secs_f32() / t.total.as_secs_f32().max(1.0), AMBER)
        } else if let Some(t) = self.track.as_ref().filter(|t| t.playing && t.dur > 0.0) {
            ((self.head.now(t) / t.dur) as f32, self.accent)
        } else {
            return;
        };
        c.rrect(Rect::new(8.0, 2.0, 116.0, 2.0), 1.0, WHITE, 0.16);
        c.rrect(Rect::new(8.0, 2.0, 116.0 * v.clamp(0.02, 1.0), 2.0), 1.0, col, 1.0);
    }

    fn idle(&mut self, c: &mut Canvas) {
        let w = self.txt(c, &local(false), 15.0, 16.0, 13.0, SEMI, WHITE, 0.96, 200.0);
        self.txt(c, &weekday(), 15.0 + w + 8.0, 16.0, 13.0, REG, WHITE, 0.55, 200.0);
        let mut x = 15.0 + w + 8.0 + self.width(&weekday(), 13.0, REG, 200.0) + 10.0;
        if let Some((t, i, col)) = self.weather.as_ref().map(|w| (format!("{}\u{b0}", w.temp), sky_icon(w.sky, w.day), sky_color(w.sky, w.day))) {
            self.ico(c, i, x + 8.0, 16.0, 16.0, col, 0.95);
            x += 18.0 + self.txt(c, &t, x + 18.0, 16.0, 13.0, SEMI, WHITE, 0.9, 60.0) + 10.0;
        }
        if self.quiet.is_some() {
            self.ico(c, ic::MOON, x + 6.0, 16.0, 14.0, WHITE, 0.55);
        }
        if self.camera_on() {
            c.circle(8.0, 16.0, 2.5, GREEN, 1.0);
        }
    }

    fn music_pill(&mut self, c: &mut Canvas, w: f32) {
        c.glow(6.0, 17.0, 90.0, 46.0, self.accent, 0.24);
        self.art(c, Rect::new(6.0, 6.0, 23.0, 23.0), 11.5);
        let t = self.title().0;
        self.txt(c, &t, 39.0, 17.5, 13.0, SEMI, WHITE, 0.95, 170.0);
        self.sound_bars(c, w - 31.0, 17.5, 16.0, self.accent);
    }

    fn talk_pill(&mut self, c: &mut Canvas, w: f32) {
        let Some(t) = self.talk() else { return };
        let mut x = 21.0;
        let faces = self.faces(3);
        if faces.is_empty() {
            self.ico(c, ic::PHONES, x, 19.0, 19.0, GREEN, 1.0);
            x += 18.0;
        }
        for i in faces.iter().rev() {
            // Draw right to left so the first face is on top.
            let k = faces.iter().position(|f| f == i).unwrap() as f32;
            self.avatar(c, *i, 21.0 + k * 17.0, 19.0, 12.0);
        }
        x += faces.len() as f32 * 17.0 + if faces.is_empty() { 0.0 } else { 2.0 };
        let time = clock(t.since.elapsed().as_secs());
        let tw = self.txt_right(c, &time, w - 46.0, 19.0, 12.0, WHITE, DIM);
        let who = self.speaker().unwrap_or(t.title.clone());
        self.txt(c, &who, x, 19.0, 13.0, SEMI, WHITE, 0.95, w - 46.0 - tw - 10.0 - x);
        self.chip(c, Act::Mic, if t.muted { ic::MIC_OFF } else { ic::MIC }, w - 20.0, 19.0, 14.0, t.muted.then_some(RED));
    }

    /// Who to show: people talking first, then the order Discord gives.
    fn faces(&self, max: usize) -> Vec<usize> {
        let Some(c) = &self.call else { return vec![] };
        let mut v: Vec<usize> = (0..c.peers.len()).collect();
        v.sort_by_key(|i| (!c.peers[*i].speaking, *i));
        v.truncate(max);
        // Keep places steady while the same people are shown.
        v.sort();
        v
    }

    fn speaker(&self) -> Option<String> {
        let c = self.call.as_ref()?;
        c.peers.iter().find(|p| p.speaking && p.id != c.me).map(|p| p.name.clone())
    }

    fn timer_pill(&mut self, c: &mut Canvas) {
        let Some(t) = &self.timer else { return };
        let left = t.left(Instant::now());
        let (f, paused) = (left.as_secs_f32() / t.total.as_secs_f32().max(1.0), t.paused.is_some());
        c.ring(20.0, 17.0, 8.0, 2.5, 1.0, AMBER, 0.25);
        c.ring(20.0, 17.0, 8.0, 2.5, f.max(0.001), AMBER, 1.0);
        let s = clock(left.as_secs_f32().ceil() as u64);
        self.txt(c, &s, 38.0, 17.0, 14.0, SEMI, AMBER, if paused { 0.55 } else { 1.0 }, 80.0);
    }

    fn volume(&mut self, c: &mut Canvas, w: f32) {
        let v = if self.vol_muted { 0.0 } else { self.vol };
        let i = if v == 0.0 { ic::VOL_OFF } else if v < 0.4 { ic::VOL_LOW } else { ic::VOL };
        self.ico(c, i, 24.0, 19.0, 19.0, WHITE, 0.95);
        let g = self.glide(Act::Sel, 3, v);
        let bw = w - 44.0 - 52.0;
        c.rrect(Rect::new(44.0, 16.0, bw, 6.0), 3.0, WHITE, 0.17);
        c.rrect(Rect::new(44.0, 16.0, (bw * g).max(6.0), 6.0), 3.0, WHITE, if v == 0.0 { 0.3 } else { 1.0 });
        self.txt_right(c, &format!("{}", (v * 100.0).round()), w - 18.0, 19.0, 13.0, WHITE, 0.9);
    }

    fn new_track(&mut self, c: &mut Canvas, w: f32) {
        c.glow(20.0, 20.0, 190.0, 90.0, self.accent, 0.30);
        self.art(c, Rect::new(10.0, 10.0, 42.0, 42.0), 11.0);
        let (t, a) = self.title();
        self.txt(c, &t, 64.0, 22.0, 14.0, SEMI, WHITE, 1.0, 250.0);
        self.txt(c, &a, 64.0, 41.0, 12.0, REG, WHITE, DIM, 250.0);
        self.sound_bars(c, w - 36.0, 31.0, 22.0, self.accent);
    }

    fn note(&mut self, c: &mut Canvas) {
        let (i, t, col) = self.note_text();
        self.ico(c, i, 23.0, 19.0, 19.0, col, 1.0);
        self.txt(c, &t, 40.0, 19.0, 13.0, SEMI, WHITE, 0.96, 320.0);
    }

    fn message(&mut self, c: &mut Canvas) {
        let Hud::Message(a, b) = self.note.clone() else { return };
        let cy = if b.is_empty() { 21.0 } else { 29.0 };
        c.circle(29.0, cy, 15.0, self.system_accent, 0.22);
        self.ico(c, ic::BELL, 29.0, cy, 18.0, WHITE, 1.0);
        self.txt(c, &a, 54.0, if b.is_empty() { cy } else { 20.5 }, 13.5, SEMI, WHITE, 1.0, 320.0);
        if !b.is_empty() {
            self.txt(c, &b, 54.0, 38.5, 12.5, REG, WHITE, DIM, 320.0);
        }
    }

    fn drop_hint(&mut self, c: &mut Canvas, w: f32) {
        c.glow(w / 2.0, 84.0, 170.0, 80.0, self.system_accent, 0.32);
        self.ico(c, ic::TRAY, w / 2.0, 32.0, 28.0, WHITE, 1.0);
        self.txt_mid(c, tr("Drop to keep on the shelf"), w / 2.0, 60.0, 13.0, SEMI, WHITE, 0.92);
    }

    // ---- panel ---------------------------------------------------------------

    fn panel(&mut self, c: &mut Canvas) {
        let [hero, message, weather, talk, timer, shelf] = self.panel_parts();
        if hero > 120.0 { self.hero_music(c) } else { self.hero_clock(c) }
        let mut y = hero;
        if message > 0.0 {
            self.message_card(c, y);
            y += message;
        }
        if weather > 0.0 {
            self.weather_card(c, y);
            y += weather;
        }
        if talk > 0.0 {
            self.talk_card(c, y);
            y += talk;
        }
        if timer > 0.0 {
            self.timer_card(c, y);
            y += timer;
        }
        if shelf > 0.0 {
            self.shelf_card(c, y);
            y += shelf;
        }
        self.dock(c, y);
    }

    fn hero_music(&mut self, c: &mut Canvas) {
        let Some(t) = self.track.clone() else { return };
        let w = PANEL_W;
        let col = self.accent;
        c.glow(50.0, 30.0, 300.0, 190.0, col, 0.30);
        self.zone(c, Act::Player, Rect::new(16.0, 16.0, 270.0, 66.0));
        self.art(c, Rect::new(16.0, 16.0, 66.0, 66.0), 15.0);
        // The words wait until the travelling cover has passed them.
        let k = if self.flying { ((self.xf.v - 0.6) / 0.3).clamp(0.0, 1.0) } else { 1.0 };
        self.txt(c, &t.title, 96.0, 38.0, 16.0, SEMI, WHITE, k, 240.0);
        self.txt(c, &t.artist, 96.0, 60.0, 13.0, REG, WHITE, DIM * k, 240.0);
        self.sound_bars(c, w - 38.0, 49.0, 24.0, col);
        // Songs run from left to right in every language.
        let mirror = c.mirror.take();
        let pos = if self.down == Some(Act::Seek) { self.drag_val as f64 * t.dur } else { self.head.now(&t) };
        let y = 101.0;
        if t.dur > 0.0 {
            self.txt(c, &clock(pos as u64), 16.0, y, 11.0, REG, WHITE, 0.55, 60.0);
            self.txt_right(c, &format!("-{}", clock((t.dur - pos).max(0.0) as u64)), w - 16.0, y, 11.0, WHITE, 0.55);
            let f = (pos / t.dur) as f32;
            if t.can_seek {
                self.slider(c, Act::Seek, 58.0, y, w - 116.0, f, WHITE);
            } else {
                c.rrect(Rect::new(58.0, y - 2.0, w - 116.0, 4.0), 2.0, WHITE, 0.17);
                c.rrect(Rect::new(58.0, y - 2.0, ((w - 116.0) * f).max(4.0), 4.0), 2.0, WHITE, 0.95);
            }
        } else {
            self.txt_mid(c, if t.playing { tr("Live") } else { tr("Paused") }, w / 2.0, y, 11.0, SEMI, WHITE, 0.55);
        }
        let (cx, cy) = (w / 2.0, 139.0);
        let dim = |on: bool| if on { WHITE } else { Rgb(120, 120, 126) };
        self.btn(c, Act::Prev, ic::PREV, cx - 60.0, cy, 19.0, 25.0, dim(t.can_prev));
        self.btn(c, Act::Next, ic::NEXT, cx + 60.0, cy, 19.0, 25.0, dim(t.can_next));
        self.zone(c, Act::Toggle, Rect::new(cx - 21.0, cy - 21.0, 42.0, 42.0));
        let (h, p) = (self.hover(Act::Toggle), self.press(Act::Toggle));
        c.circle(cx, cy, (20.5 + h) * p, WHITE, 0.96);
        // The two shapes trade places instead of blinking.
        let k = self.glide(Act::Toggle, 3, t.playing as u8 as f32);
        self.ico(c, ic::PLAY, cx, cy, 25.0 * (0.6 + 0.4 * (1.0 - k)) * p, BODY, 1.0 - k);
        self.ico(c, ic::PAUSE, cx, cy, 25.0 * (0.6 + 0.4 * k) * p, BODY, k);
        c.mirror = mirror;
        if !self.lyrics.is_empty() {
            let n = self.lyric_at();
            if n != self.lyric_drawn {
                self.lyric_drawn = n;
                self.ease.insert((Act::Sel, 20), (Spring::new(0.0, 16.0, 1.0, 0.01), true));
            }
            let a = self.glide(Act::Sel, 20, 1.0);
            let s = n.checked_sub(1).map_or("", |i| &self.lyrics[i].1).to_owned();
            // A pause in the singing.
            let s = if s.is_empty() { "\u{266a}".to_owned() } else { s };
            let l = self.text.line(&s, 13.5, SEMI, w - 40.0);
            c.mask(&l.mask, (w - l.w) / 2.0 + l.ox, 181.0 + 5.0 * (1.0 - a) - l.h / 2.0 + l.oy, WHITE.mix(col, 0.25), 0.95 * a);
        }
    }

    fn hero_clock(&mut self, c: &mut Canvas) {
        let w = PANEL_W;
        self.txt(c, &local(false), 18.0, 42.0, 40.0, 500, WHITE, 1.0, 230.0);
        self.txt(c, &local(true), 20.0, 76.0, 13.0, REG, WHITE, DIM, 230.0);
        let mut x = w - 38.0;
        let mut gauges = vec![(tr("RAM"), self.ram, Rgb(126, 170, 255)), (tr("CPU"), self.cpu, GREEN)];
        if let Some((b, ac)) = self.battery {
            gauges.insert(0, (if ac { tr("AC") } else { tr("BAT") }, b as f32 / 100.0, if b <= 20 && !ac { RED } else { WHITE }));
        }
        for (i, (n, v, col)) in gauges.into_iter().enumerate() {
            let col = if v > 0.9 && n != tr("AC") && n != tr("BAT") { RED } else { col };
            let g = self.glide(Act::Sel, 10 + i as u8, v);
            c.ring(x, 42.0, 19.0, 3.5, 1.0, WHITE, 0.10);
            c.ring(x, 42.0, 19.0, 3.5, g.max(0.004), col, 1.0);
            self.txt_mid(c, &format!("{}", (v * 100.0).round()), x, 42.0, 12.0, SEMI, WHITE, 0.95);
            self.txt_mid(c, n, x, 76.0, 10.5, SEMI, WHITE, 0.5);
            x -= 54.0;
        }
        self.txt(c, &format!("\u{2193} {}   \u{2191} {}", speed(self.net.0), speed(self.net.1)), 20.0, 96.0, 11.5, REG, WHITE, 0.42, 230.0);
    }

    fn message_card(&mut self, c: &mut Canvas, y: f32) {
        let Some((a, b)) = self.messages.last().cloned() else { return };
        self.card(c, y, 52.0);
        let cy = y + 26.0;
        c.circle(38.0, cy, 14.0, self.system_accent, 0.20);
        self.ico(c, ic::BELL, 38.0, cy, 17.0, WHITE, 1.0);
        let more = self.messages.len() - 1;
        let mw = if more > 0 { self.txt_right(c, &format!("+{more}"), PANEL_W - 60.0, cy, 12.0, WHITE, DIM) + 8.0 } else { 0.0 };
        let max = PANEL_W - 62.0 - 60.0 - mw;
        self.txt(c, &a, 62.0, if b.is_empty() { cy } else { cy - 8.5 }, 13.0, SEMI, WHITE, 1.0, max);
        if !b.is_empty() {
            self.txt(c, &b, 62.0, cy + 9.0, 12.0, REG, WHITE, DIM, max);
        }
        self.btn(c, Act::MsgDrop, ic::CLOSE, PANEL_W - 38.0, cy, 15.0, 18.0, WHITE);
    }

    fn weather_card(&mut self, c: &mut Canvas, y: f32) {
        let Some(w) = &self.weather else { return };
        let (now, place, sky, day) = (format!("{}\u{b0}", w.temp), w.place.clone(), w.sky, w.day);
        let days: Vec<_> = w.days.iter().map(|d| (day_name(&d.date), d.sky, format!("{}\u{b0}", d.high), format!("{}\u{b0}", d.low))).collect();
        self.card(c, y, 68.0);
        self.ico(c, sky_icon(sky, day), 40.0, y + 34.0, 32.0, sky_color(sky, day), 1.0);
        self.txt(c, &now, 66.0, y + 25.0, 20.0, SEMI, WHITE, 1.0, 80.0);
        self.txt(c, &place, 66.0, y + 48.0, 12.0, REG, WHITE, DIM, 118.0);
        for (i, (name, sky, high, low)) in days.into_iter().enumerate() {
            let x = PANEL_W - 172.0 + i as f32 * 60.0;
            self.txt_mid(c, &name, x, y + 14.0, 10.5, SEMI, WHITE, 0.5);
            self.ico(c, sky_icon(sky, true), x, y + 33.0, 19.0, sky_color(sky, true), 0.95);
            let (a, b) = (self.width(&high, 11.5, SEMI, 60.0), self.width(&low, 11.5, REG, 60.0));
            let l = x - (a + b + 5.0) / 2.0 + 2.0;
            self.txt(c, &high, l, y + 53.0, 11.5, SEMI, WHITE, 0.95, 60.0);
            self.txt(c, &low, l + a + 5.0, y + 53.0, 11.5, REG, WHITE, 0.45, 60.0);
        }
    }

    fn card(&mut self, c: &mut Canvas, y: f32, h: f32) {
        c.rrect(Rect::new(12.0, y, PANEL_W - 24.0, h), 18.0, WHITE, 0.065);
    }

    fn talk_card(&mut self, c: &mut Canvas, y: f32) {
        let Some(t) = self.talk() else { return };
        self.card(c, y, 60.0);
        let (cy, w) = (y + 30.0, PANEL_W);
        let mut x = 38.0;
        let faces = self.faces(4);
        if faces.is_empty() {
            c.circle(x, cy, 17.0, GREEN, 0.16);
            self.ico(c, if t.discord { ic::PHONES } else { ic::MIC }, x, cy, 20.0, GREEN, 1.0);
            x += 28.0;
        } else {
            for k in (0..faces.len()).rev() {
                self.avatar(c, faces[k], x + k as f32 * 22.0, cy, 15.0);
            }
            x += (faces.len() - 1) as f32 * 22.0 + 25.0;
        }
        let since = clock(t.since.elapsed().as_secs());
        let right = if t.linked { 138.0 } else { 100.0 };
        let max = w - right - x;
        let sub = match (&self.call, self.speaker()) {
            (_, Some(s)) => trf("{} is talking", &[&s]),
            (Some(c), _) if c.peers.len() == 1 => trf("Just you \u{b7} {}", &[&since]),
            (Some(c), _) => trf("{} people \u{b7} {}", &[&c.peers.len().to_string(), &since]),
            _ => trf("Using your mic \u{b7} {}", &[&since]),
        };
        let talking = self.speaker().is_some();
        self.txt(c, &t.title, x, cy - 9.0, 13.5, SEMI, WHITE, 1.0, max);
        self.txt(c, &sub, x, cy + 10.0, 12.0, REG, if talking { GREEN } else { WHITE }, if talking { 0.95 } else { DIM }, max);
        let mic = if t.muted { ic::MIC_OFF } else { ic::MIC };
        if t.linked {
            let deaf = self.call.as_ref().is_some_and(|c| c.deaf);
            self.chip(c, Act::Mic, mic, w - 118.0, cy, 17.0, t.muted.then_some(RED));
            self.chip(c, Act::Deafen, if deaf { ic::PHONES_OFF } else { ic::PHONES }, w - 78.0, cy, 17.0, deaf.then_some(RED));
            self.chip(c, Act::Leave, ic::HANGUP, w - 38.0, cy, 17.0, Some(RED));
        } else {
            self.chip(c, Act::Mic, mic, w - 78.0, cy, 17.0, t.muted.then_some(RED));
            if t.discord {
                self.chip(c, Act::LinkPage, ic::PLUS, w - 38.0, cy, 17.0, None);
            } else {
                self.chip(c, Act::IgnoreMic, ic::CLOSE, w - 38.0, cy, 17.0, None);
            }
        }
    }

    fn timer_card(&mut self, c: &mut Canvas, y: f32) {
        let Some(t) = &self.timer else { return };
        let (left, total, paused) = (t.left(Instant::now()).as_secs_f32(), t.total.as_secs_f32(), t.paused.is_some());
        self.card(c, y, 48.0);
        let cy = y + 24.0;
        c.ring(38.0, cy, 11.0, 3.0, 1.0, AMBER, 0.22);
        c.ring(38.0, cy, 11.0, 3.0, (left / total.max(1.0)).max(0.001), AMBER, 1.0);
        self.txt(c, &clock(left.ceil() as u64), 62.0, cy, 18.0, SEMI, AMBER, if paused { 0.55 } else { 1.0 }, 120.0);
        self.btn(c, Act::TimerPlus, ic::PLUS, PANEL_W - 114.0, cy, 16.0, 19.0, WHITE);
        self.btn(c, Act::TimerPause, if paused { ic::PLAY } else { ic::PAUSE }, PANEL_W - 76.0, cy, 16.0, 19.0, WHITE);
        self.btn(c, Act::TimerStop, ic::CLOSE, PANEL_W - 38.0, cy, 16.0, 19.0, WHITE);
    }

    fn shelf_card(&mut self, c: &mut Canvas, y: f32) {
        self.card(c, y, 60.0);
        let cy = y + 30.0;
        let n = self.shelf.len();
        let shown = n.min(if n > 6 { 5 } else { 6 });
        for i in 0..shown {
            let x = 24.0 + i as f32 * 50.0;
            let r = Rect::new(x, cy - 22.0, 46.0, 44.0);
            self.zone(c, Act::File(i), r);
            let h = self.hover(Act::File(i));
            c.rrect(r, 11.0, WHITE, 0.10 * h);
            match self.shelf[i].1.clone() {
                Some(img) => self.pic(c, &img, Rect::new(x + 7.0, cy - 16.0, 32.0, 32.0), 3.0, 1.0),
                None => self.ico(c, ic::FILE, x + 23.0, cy, 26.0, WHITE, 0.7),
            }
        }
        if n > shown {
            self.txt(c, &format!("+{}", n - shown), 24.0 + shown as f32 * 50.0 + 8.0, cy, 13.0, SEMI, WHITE, DIM, 60.0);
        }
        self.btn(c, Act::ShelfClear, ic::CLOSE, PANEL_W - 38.0, cy, 15.0, 18.0, WHITE);
    }

    fn dock(&mut self, c: &mut Canvas, y: f32) {
        let cy = y + 24.0;
        let w = PANEL_W;
        // The microphone has its own card during a call.
        let mut x = 32.0;
        if self.talk().is_none() {
            self.btn(c, Act::Mic, if self.mic_muted { ic::MIC_OFF } else { ic::MIC }, x, cy, 17.0, 20.0, if self.mic_muted { RED } else { WHITE });
            x += 37.0;
        }
        let v = if self.vol_muted { 0.0 } else { self.vol };
        let i = if v == 0.0 { ic::VOL_OFF } else if v < 0.4 { ic::VOL_LOW } else { ic::VOL };
        self.btn(c, Act::Speaker, i, x, cy, 17.0, 20.0, WHITE);
        let right = w - 172.0;
        self.slider(c, Act::Volume, x + 26.0, cy, right - x - 26.0, v, WHITE);
        self.btn(c, Act::NewTimer, ic::TIMER, w - 143.0, cy, 17.0, 20.0, WHITE);
        self.btn(c, Act::Awake, ic::CUP, w - 106.0, cy, 17.0, 20.0, if self.awake { AMBER } else { WHITE });
        self.btn(c, Act::Search, ic::SEARCH, w - 69.0, cy, 17.0, 20.0, WHITE);
        self.btn(c, Act::Settings, ic::GEAR, w - 32.0, cy, 17.0, 20.0, WHITE);
        // Names appear under the icon being pointed at, so nothing has to be guessed.
        let names = [
            (Act::Mic, 32.0, if self.mic_muted { tr("Unmute mic") } else { tr("Mute mic") }),
            (Act::Speaker, x, if self.vol_muted { tr("Unmute") } else { tr("Mute") }),
            (Act::NewTimer, w - 143.0, tr("5 min timer")),
            (Act::Awake, w - 106.0, tr("Keep awake")),
            (Act::Search, w - 69.0, tr("Search")),
            (Act::Settings, w - 32.0, tr("Settings")),
        ];
        for (a, x, s) in names {
            if a == Act::Mic && self.talk().is_some() {
                continue;
            }
            let h = self.hover(a);
            if h > 0.02 {
                let half = self.width(s, 10.5, SEMI, 200.0) / 2.0;
                self.txt_mid(c, s, x.clamp(half + 14.0, w - half - 14.0), cy + 26.0, 10.5, SEMI, WHITE, 0.7 * h);
            }
        }
    }

    // ---- search --------------------------------------------------------------

    /// One line of editable text with caret. `hide` shows dots.
    fn edit(&mut self, c: &mut Canvas, field: Option<usize>, x: f32, cy: f32, w: f32, size: f32, hint: &str) {
        let (e, active, hide) = match field {
            None => (&self.query, true, false),
            Some(i) => (&self.fields[i], self.field == i, i == 1),
        };
        let (s, at, all) = (e.s.clone(), e.utf16_at(), e.all);
        let (s, at) = if hide {
            ("\u{2022}".repeat(s.chars().count()), e.s[..e.at].chars().count())
        } else {
            (s, at)
        };
        let blink = self.calm || self.typed_at.elapsed().as_millis() / 530 % 2 == 0;
        if s.is_empty() {
            self.txt(c, hint, if c.mirror.is_some() { x + 4.0 } else { x }, cy, size, REG, WHITE, FAINT, w);
        }
        let caret = self.text.caret(&s, size, REG, at);
        // From here on in plain left to right places. The text keeps to the side where
        // reading starts, and slides along only when it is longer than the field.
        let mirror = c.mirror.take();
        let x = mirror.map_or(x, |full| full - x - w);
        let len = self.width(&s, size, REG, 6000.0);
        let scroll = if len + 4.0 <= w {
            if mirror.is_some() { len + 2.0 - w } else { 0.0 }
        } else if crate::text::is_rtl(&s) {
            (len + 2.0 - w).min(caret - 2.0)
        } else {
            (caret - w + 4.0).max(0.0)
        };
        c.clipped(Rect::new(x - 1.0, cy - size * 1.2, w + 2.0, size * 2.4), |c| {
            if !s.is_empty() {
                let l: Rc<Line> = self.text.line(&s, size, REG, 6000.0);
                if all {
                    c.rrect(Rect::new(x - scroll - 2.0, cy - size * 0.75, l.w + 4.0, size * 1.5), 4.0, self.system_accent, 0.45);
                }
                c.mask(&l.mask, x - scroll + l.ox, cy - l.h / 2.0 + l.oy, WHITE, 1.0);
            }
            if active && blink && !all {
                c.rrect(Rect::new(x + caret - scroll - 0.2, cy - size * 0.62, 1.6, size * 1.24), 0.8, self.system_accent, 1.0);
            }
        });
        c.mirror = mirror;
    }

    fn search(&mut self, c: &mut Canvas) {
        let w = SEARCH_W;
        self.zone(c, Act::Sel, Rect::new(0.0, 0.0, w, 900.0));
        self.ico(c, ic::SEARCH, 29.0, BAR_H / 2.0, 22.0, WHITE, 0.75);
        self.edit(c, None, 52.0, BAR_H / 2.0, w - 76.0, 18.0, tr("Search apps, files, settings, or calculate"));
        let n = self.hits.len();
        if n == 0 {
            let t = if building() { tr("Reading your drives for the first time. Files appear when this is done.") }
                else if self.query.s.is_empty() { tr("Try \u{201c}timer 10 min\u{201d}, \u{201c}*.pdf invoice\u{201d} or \u{201c}15% of 240\u{201d}") }
                else { "" };
            self.txt(c, t, 24.0, BAR_H + 9.0, 12.0, REG, WHITE, 0.5, w - 48.0);
            return;
        }
        c.rrect(Rect::new(18.0, BAR_H, w - 36.0, 1.0), 0.0, WHITE, 0.09);
        let top = BAR_H + 7.0;
        let sel = self.sel.min(n - 1);
        let sy = self.glide(Act::Sel, 0, sel as f32);
        c.rrect(Rect::new(8.0, top + sy * ROW_H, w - 16.0, ROW_H), 14.0, WHITE, 0.10);
        for i in 0..n {
            let h = self.hits[i].clone();
            let y = top + i as f32 * ROW_H;
            let cy = y + ROW_H / 2.0;
            self.zone(c, Act::Row(i), Rect::new(8.0, y, w - 16.0, ROW_H));
            let img = h.icon_path().and_then(|p| self.hit_icons.get(&p).cloned());
            match img {
                Some(img) => self.pic(c, &img, Rect::new(20.0, cy - 14.0, 28.0, 28.0), 0.0, 1.0),
                None => {
                    let i = match h.kind {
                        Kind::App => ic::APP,
                        Kind::Window => ic::WINDOW,
                        Kind::File => ic::FILE,
                        Kind::Folder => ic::FOLDER,
                        Kind::Setting => ic::GEAR,
                        Kind::Command => ic::POWER,
                        Kind::Calc => ic::CALC,
                        Kind::Timer => ic::TIMER,
                        Kind::Web => ic::GLOBE,
                    };
                    let a = if h.icon_path().is_some() { 0.35 } else { 0.85 };
                    self.ico(c, i, 34.0, cy, 22.0, WHITE, a);
                }
            }
            let ask = self.confirm && i == sel;
            let big = h.kind == Kind::Calc;
            let title = if ask { trf("Press Enter again: {}", &[&h.title.to_lowercase()]) } else { h.title };
            let col = if ask { RED } else { WHITE };
            if matches!(h.kind, Kind::File | Kind::Folder) {
                self.txt(c, &title, 60.0, cy - 8.5, 14.0, SEMI, col, 0.97, w - 100.0);
                self.txt(c, &h.sub, 60.0, cy + 10.0, 11.5, REG, WHITE, 0.5, w - 100.0);
            } else {
                let kw = self.txt_right(c, &h.sub, w - 26.0, cy, 11.5, WHITE, 0.45);
                self.txt(c, &title, 60.0, cy, if big { 18.0 } else { 14.0 }, SEMI, col, 0.97, w - 100.0 - kw);
            }
        }
        // Tells what the keys do for the selected row, so nothing has to be remembered.
        let y = top + n as f32 * ROW_H + 14.0;
        let keys = match self.hits[sel].kind {
            Kind::File | Kind::Folder => tr("Enter open   \u{b7}   Ctrl+Enter show in folder   \u{b7}   Ctrl+C copy path"),
            Kind::App => tr("Enter open   \u{b7}   Ctrl+Shift+Enter run as administrator"),
            Kind::Window => tr("Enter switch to window"),
            Kind::Calc => tr("Enter copy result"),
            _ => tr("Enter run   \u{b7}   Esc close"),
        };
        self.txt(c, keys, 24.0, y, 11.0, REG, WHITE, 0.42, w - 150.0);
        if building() {
            self.txt_right(c, tr("Indexing files"), w - 24.0, y, 11.0, AMBER, 0.8);
        }
    }

    // ---- settings ------------------------------------------------------------

    fn header(&mut self, c: &mut Canvas, t: &str) {
        self.btn(c, Act::Back, ic::BACK, 30.0, 30.0, 16.0, 20.0, WHITE);
        self.txt(c, t, 54.0, 30.0, 16.0, SEMI, WHITE, 1.0, 280.0);
    }

    fn line(&mut self, c: &mut Canvas, a: Act, y: f32, w: f32) -> f32 {
        let r = Rect::new(10.0, y, w - 20.0, 38.0);
        self.zone(c, a, r);
        let h = self.hover(a);
        c.rrect(r, 12.0, WHITE, 0.07 * h);
        y + 19.0
    }

    fn settings(&mut self, c: &mut Canvas) {
        let w = PANEL_W;
        self.header(c, tr("Settings"));
        let mut y = 56.0;
        if self.theme() > 0 && !self.transparency {
            self.txt(c, tr("Transparency is off"), 24.0, y + 19.0, 12.5, REG, AMBER, 1.0, 140.0);
        } else {
            self.txt(c, tr("Theme"), 24.0, y + 19.0, 13.5, REG, WHITE, 0.94, 140.0);
        }
        let (names, sw) = ([tr("Black"), tr("Glass"), tr("Liquid")], 66.0);
        let x = w - 24.0 - sw * 3.0;
        c.rrect(Rect::new(x, y + 4.0, sw * 3.0, 30.0), 15.0, WHITE, 0.09);
        let on = self.glide(Act::Theme(0), 3, self.theme() as f32);
        c.rrect(Rect::new(x + on * sw + 2.0, y + 6.0, sw - 4.0, 26.0), 13.0, WHITE, 0.92);
        for (i, n) in names.into_iter().enumerate() {
            let a = Act::Theme(i as u8);
            self.zone(c, a, Rect::new(x + i as f32 * sw, y + 2.0, sw, 34.0));
            let near = (1.0 - (on - i as f32).abs()).clamp(0.0, 1.0);
            let h = self.hover(a);
            self.txt_mid(c, n, x + (i as f32 + 0.5) * sw, y + 19.0, 12.0, SEMI, WHITE.mix(BODY, near), 0.7 + 0.3 * near.max(h));
        }
        y += 38.0;
        for (k, label, d) in OPTIONS {
            let a = Act::Opt(k);
            let cy = self.line(c, a, y, w);
            self.txt(c, tr(label), 24.0, cy, 13.5, REG, WHITE, 0.94, 280.0);
            let on = if *k == "autostart" { crate::sys::autostart() } else { self.cfg.on(k, *d) };
            let t = self.glide(a, 1, on as u8 as f32);
            let r = Rect::new(w - 62.0, cy - 10.5, 38.0, 21.0);
            c.rrect(r, 10.5, WHITE, 0.16);
            c.rrect(r, 10.5, self.system_accent, t);
            c.circle(r.x + 10.5 + 17.0 * t, cy, 8.0, WHITE, 1.0);
            y += 38.0;
        }
        let cy = self.line(c, Act::LinkPage, y, w);
        self.txt(c, tr("Discord"), 24.0, cy, 13.5, REG, WHITE, 0.94, 120.0);
        let (s, col) = match &self.link {
            Link::Off => (tr("Connect"), self.system_accent),
            Link::Waiting => (tr("Not running"), WHITE),
            Link::Asking => (tr("Waiting for you"), AMBER),
            Link::Ready => (tr("Connected"), GREEN),
            Link::Failed(_) => (tr("Needs attention"), RED),
        };
        self.txt_right(c, s, w - 42.0, cy, 12.5, col, 0.9);
        self.ico(c, ic::FWD, w - 30.0, cy, 15.0, WHITE, 0.5);
        y += 38.0;
        let cy = self.line(c, Act::Weather, y, w);
        self.txt(c, tr("Weather"), 24.0, cy, 13.5, REG, WHITE, 0.94, 120.0);
        let s = self.cfg.get("weather_place").unwrap_or(tr("Choose a city")).to_owned();
        self.txt_right(c, &s, w - 42.0, cy, 12.5, WHITE, DIM);
        self.ico(c, ic::FWD, w - 30.0, cy, 15.0, WHITE, 0.5);
        y += 38.0;
        let cy = self.line(c, Act::Update, y, w);
        self.txt(c, tr("Updates"), 24.0, cy, 13.5, REG, WHITE, 0.94, 120.0);
        let (s, col) = match &self.update {
            Update::Unknown => (tr("Check now").to_owned(), WHITE),
            Update::Checking => (tr("Checking").into(), WHITE),
            Update::Latest => (tr("Up to date").into(), GREEN),
            Update::New(v) => (trf("Get {}", &[v]), self.system_accent),
            Update::Failed => (tr("Could not check").into(), AMBER),
        };
        self.txt_right(c, &s, w - 26.0, cy, 12.5, col, 0.75);
        y += 38.0;
        let cy = self.line(c, Act::Reindex, y, w);
        self.txt(c, tr("Rebuild file index"), 24.0, cy, 13.5, REG, WHITE, 0.94, 200.0);
        let s = if building() { tr("Working") } else { tr("Run") };
        self.txt_right(c, s, w - 26.0, cy, 12.5, WHITE, DIM);
        y += 38.0;
        let cy = y + 20.0;
        // The invisible mark keeps the two parts in reading order.
        let mark = if arabic() { "\u{200f}" } else { "" };
        let t = format!("Winland {}{mark}  \u{b7}  {mark}{}", env!("CARGO_PKG_VERSION"), trf("{} to search", &[&self.hotkey]));
        self.txt(c, &t, 24.0, cy, 11.5, REG, WHITE, 0.45, 280.0);
        self.zone(c, Act::Quit, Rect::new(w - 66.0, cy - 13.0, 50.0, 26.0));
        let h = self.hover(Act::Quit);
        c.rrect(Rect::new(w - 66.0, cy - 13.0, 50.0, 26.0), 13.0, RED, 0.10 + 0.12 * h);
        self.txt_mid(c, tr("Quit"), w - 41.0, cy, 12.0, SEMI, RED, 1.0);
    }

    fn pill(&mut self, c: &mut Canvas, a: Act, t: &str, x: f32, cy: f32, strong: bool) -> f32 {
        let tw = self.width(t, 13.0, SEMI, 200.0);
        let r = Rect::new(x, cy - 16.0, tw + 32.0, 32.0);
        self.zone(c, a, r);
        let h = self.hover(a);
        if strong {
            c.rrect(r, 16.0, WHITE, 0.90 + 0.10 * h);
        } else {
            c.rrect(r, 16.0, WHITE, 0.10 + 0.06 * h);
        }
        self.txt_mid(c, t, r.cx(), cy, 13.0, SEMI, if strong { BODY } else { WHITE }, 1.0);
        r.w
    }

    fn link_page(&mut self, c: &mut Canvas) {
        let w = PANEL_W + 28.0;
        self.header(c, tr("Discord"));
        if self.link == Link::Ready {
            self.ico(c, ic::CHECK, w / 2.0, 124.0, 44.0, GREEN, 1.0);
            self.txt_mid(c, tr("Discord is connected"), w / 2.0, 170.0, 16.0, SEMI, WHITE, 1.0);
            self.txt_mid(c, tr("Join a voice channel and it shows up here."), w / 2.0, 194.0, 12.5, REG, WHITE, DIM);
            self.pill(c, Act::Unlink, tr("Disconnect"), w / 2.0 - 52.0, 300.0, false);
            return;
        }
        let steps = [
            tr("Discord only lets you control voice from an app you own,"),
            tr("so this uses a free one of yours. It takes a minute."),
        ];
        for (i, s) in steps.iter().enumerate() {
            self.txt(c, s, 24.0, 62.0 + i as f32 * 18.0, 12.5, REG, WHITE, DIM, w - 48.0);
        }
        let list = [
            tr("Create an application on the developer page"),
            tr("Under OAuth2, add the redirect  http://localhost  and save"),
            tr("Copy its Client ID and Client Secret into the boxes below"),
        ];
        for (i, s) in list.iter().enumerate() {
            let y = 108.0 + i as f32 * 23.0;
            c.circle(33.0, y, 8.5, WHITE, 0.12);
            self.txt_mid(c, &(i + 1).to_string(), 33.0, y, 10.5, SEMI, WHITE, 0.9);
            self.txt(c, s, 50.0, y, 12.5, REG, WHITE, 0.9, w - 70.0);
        }
        let has = self.cfg.get("discord_secret").is_some();
        let hints = ["Client ID", if has { tr("Client Secret (saved)") } else { "Client Secret" }];
        for i in 0..2 {
            let r = Rect::new(20.0, 182.0 + i as f32 * 46.0, w - 40.0, 38.0);
            self.zone(c, Act::Field(i), r);
            let on = self.glide(Act::Field(i), 1, (self.field == i) as u8 as f32);
            c.rrect(r, 12.0, self.system_accent, 0.75 * on);
            c.rrect(r.inset(1.5), 10.5, BODY, on);
            c.rrect(r.inset(1.5), 10.5, WHITE, 0.08);
            self.edit(c, Some(i), r.x + 14.0, r.cy(), r.w - 28.0, 13.5, hints[i]);
        }
        let (s, col) = match &self.link {
            Link::Failed(e) => (e.clone(), RED),
            Link::Asking => (tr("Press Authorize in the Discord window").into(), AMBER),
            Link::Waiting => (tr("Start Discord, then this connects").into(), AMBER),
            _ => (String::new(), WHITE),
        };
        self.txt(c, &s, 24.0, 286.0, 12.5, REG, col, 1.0, w - 48.0);
        let a = self.pill(c, Act::Connect, tr("Connect"), 20.0, 320.0, true);
        self.pill(c, Act::Portal, tr("Open developer page"), 28.0 + a, 320.0, false);
    }
}
