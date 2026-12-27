//! Text through DirectWrite: full shaping, font fallback and right-to-left scripts,
//! rendered on the CPU into small coverage bitmaps that are cached per line.

use crate::gfx::Mask;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{BOOL, HSTRING, IUnknown, IUnknownImpl, Ref, Result, implement, w};

pub const REG: u16 = 400;
pub const SEMI: u16 = 600;

/// One shaped line. Sizes are in layout units, the mask is in device pixels.
pub struct Line {
    pub mask: Mask,
    /// Offset of the mask from the line's top left corner.
    pub ox: f32,
    pub oy: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(PartialEq, Eq, Hash)]
struct Key(String, u16, u16, u16);

pub struct Text {
    factory: IDWriteFactory2,
    family: HSTRING,
    formats: HashMap<(u16, u16), (IDWriteTextFormat, IDWriteInlineObject)>,
    cache: HashMap<Key, (Rc<Line>, u32)>,
    frame: u32,
    scale: f32,
}

type Runs = RefCell<Vec<(RECT, Vec<u8>)>>;

#[implement(IDWriteTextRenderer)]
struct Sink {
    factory: IDWriteFactory2,
    runs: Runs,
}

impl IDWritePixelSnapping_Impl for Sink_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> Result<BOOL> {
        Ok(false.into())
    }
    fn GetCurrentTransform(&self, _: *const core::ffi::c_void, m: *mut DWRITE_MATRIX) -> Result<()> {
        unsafe { *m = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() } };
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for Sink_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const core::ffi::c_void,
        x: f32,
        y: f32,
        mode: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        _: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        unsafe {
            let a = self.factory.CreateGlyphRunAnalysis(
                run,
                None,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                mode,
                DWRITE_GRID_FIT_MODE_DISABLED,
                DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE,
                x,
                y.round(),
            )?;
            let r = a.GetAlphaTextureBounds(DWRITE_TEXTURE_ALIASED_1x1)?;
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            if w > 0 && h > 0 {
                let mut buf = vec![0u8; (w * h) as usize];
                a.CreateAlphaTexture(DWRITE_TEXTURE_ALIASED_1x1, &r, &mut buf)?;
                self.runs.borrow_mut().push((r, buf));
            }
        }
        Ok(())
    }
    fn DrawUnderline(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }
    fn DrawStrikethrough(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }
    fn DrawInlineObject(
        &self,
        ctx: *const core::ffi::c_void,
        x: f32,
        y: f32,
        obj: Ref<IDWriteInlineObject>,
        side: BOOL,
        rtl: BOOL,
        fx: Ref<IUnknown>,
    ) -> Result<()> {
        // The ellipsis of a trimmed line.
        let me: IDWriteTextRenderer = self.to_interface();
        if let Some(o) = obj.as_ref() {
            unsafe { o.Draw(Some(ctx), &me, x, y, side.into(), rtl.into(), fx.as_ref())? };
        }
        Ok(())
    }
}

/// Which way a line runs: the first letter decides. With an Arabic interface any
/// Arabic in it does, because its sentences may begin with a name in Latin letters.
pub fn is_rtl(s: &str) -> bool {
    let rtl = |c: char| matches!(c as u32, 0x590..=0x8FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF);
    if s.contains(":\\") {
        return false;
    }
    let mut letters = s.chars().filter(|c| c.is_alphabetic());
    if crate::lang::arabic() { letters.any(rtl) } else { letters.next().is_some_and(rtl) }
}

impl Text {
    pub fn new() -> Result<Text> {
        unsafe {
            let factory: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let mut fonts = None;
            factory.GetSystemFontCollection(&mut fonts, false)?;
            let has = |n: &HSTRING| {
                let (mut i, mut ok) = (0, BOOL(0));
                fonts.as_ref().is_some_and(|f| f.FindFamilyName(n, &mut i, &mut ok).is_ok() && ok.as_bool())
            };
            let family = ["Segoe UI Variable Text", "Segoe UI", "Inter"]
                .into_iter()
                .map(HSTRING::from)
                .find(has)
                .unwrap_or_else(|| "Arial".into());
            Ok(Text { factory, family, formats: HashMap::new(), cache: HashMap::new(), frame: 0, scale: 1.0 })
        }
    }

    pub fn set_scale(&mut self, s: f32) {
        if s != self.scale {
            self.scale = s;
            self.formats.clear();
            self.cache.clear();
        }
    }

    pub fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
    }

    /// Drops every line the last frame did not use.
    pub fn trim(&mut self) {
        let f = self.frame;
        self.cache.retain(|_, v| v.1 == f);
        self.cache.shrink_to_fit();
    }

    fn format(&mut self, size: f32, weight: u16) -> Result<&(IDWriteTextFormat, IDWriteInlineObject)> {
        let k = ((size * 4.0) as u16, weight);
        if !self.formats.contains_key(&k) {
            unsafe {
                // Large text uses the display cut of the variable font when present.
                let fam = if size >= 20.0 && self.family == *"Segoe UI Variable Text" {
                    HSTRING::from("Segoe UI Variable Display")
                } else {
                    self.family.clone()
                };
                let f = self.factory.CreateTextFormat(
                    &fam,
                    None,
                    DWRITE_FONT_WEIGHT(weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size * self.scale,
                    w!(""),
                )?;
                f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let e = self.factory.CreateEllipsisTrimmingSign(&f)?;
                self.formats.insert(k, (f, e));
            }
        }
        Ok(&self.formats[&k])
    }

    fn layout(&mut self, s: &str, size: f32, weight: u16, max_w: f32) -> Result<IDWriteTextLayout> {
        let px = (max_w * self.scale).clamp(1.0, 8000.0);
        let (fmt, dots) = self.format(size, weight)?.clone();
        let u: Vec<u16> = s.encode_utf16().filter(|c| *c != 10 && *c != 13).collect();
        unsafe {
            let l = self.factory.CreateTextLayout(&u, &fmt, px, 1000.0)?;
            if is_rtl(s) {
                l.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT)?;
                // Keep it flush with the left edge of its box, like everything else.
                l.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?;
            }
            l.SetTrimming(
                &DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 },
                &dots,
            )?;
            Ok(l)
        }
    }

    /// Shapes and rasterizes a line, cut with an ellipsis at `max_w`.
    pub fn line(&mut self, s: &str, size: f32, weight: u16, max_w: f32) -> Rc<Line> {
        let key = Key(s.to_owned(), (size * 4.0) as u16, weight, max_w.min(6000.0) as u16);
        if let Some(e) = self.cache.get_mut(&key) {
            e.1 = self.frame;
            return e.0.clone();
        }
        let l = Rc::new(self.render(s, size, weight, max_w).unwrap_or(Line {
            mask: Mask::default(),
            ox: 0.0,
            oy: 0.0,
            w: 0.0,
            h: size * 1.33,
        }));
        self.cache.insert(key, (l.clone(), self.frame));
        l
    }

    fn render(&mut self, s: &str, size: f32, weight: u16, max_w: f32) -> Result<Line> {
        let l = self.layout(s, size, weight, max_w)?;
        unsafe {
            let sink = windows::core::ComObject::new(Sink { factory: self.factory.clone(), runs: Default::default() });
            let r: IDWriteTextRenderer = sink.to_interface();
            l.Draw(None, &r, 0.0, 0.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            let runs = sink.runs.take();
            let mut b = RECT { left: i32::MAX, top: i32::MAX, right: i32::MIN, bottom: i32::MIN };
            for (r, _) in &runs {
                b.left = b.left.min(r.left);
                b.top = b.top.min(r.top);
                b.right = b.right.max(r.right);
                b.bottom = b.bottom.max(r.bottom);
            }
            let k = 1.0 / self.scale;
            let (w, h) = (m.widthIncludingTrailingWhitespace * k, m.height * k);
            if runs.is_empty() {
                return Ok(Line { mask: Mask::default(), ox: 0.0, oy: 0.0, w, h });
            }
            let (mw, mh) = (b.right - b.left, b.bottom - b.top);
            let mut data = vec![0u8; (mw * mh) as usize];
            for (r, a) in &runs {
                let rw = (r.right - r.left) as usize;
                for (i, row) in a.chunks_exact(rw).enumerate() {
                    let o = ((r.top - b.top) as usize + i) * mw as usize + (r.left - b.left) as usize;
                    for (d, s) in data[o..o + rw].iter_mut().zip(row) {
                        *d = (*d).max(*s);
                    }
                }
            }
            Ok(Line { mask: Mask { w: mw, h: mh, data }, ox: b.left as f32 * k, oy: b.top as f32 * k, w, h })
        }
    }

    /// Caret position after `chars` UTF-16 units, in layout units.
    pub fn caret(&mut self, s: &str, size: f32, weight: u16, utf16: usize) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        let Ok(l) = self.layout(s, size, weight, 6000.0) else { return 0.0 };
        let (mut x, mut y, mut m) = (0.0, 0.0, DWRITE_HIT_TEST_METRICS::default());
        if unsafe { l.HitTestTextPosition(utf16 as u32, false, &mut x, &mut y, &mut m) }.is_err() {
            // Not available everywhere (Wine): the width of what is before it, without mixed directions.
            let before: String = char::decode_utf16(s.encode_utf16().take(utf16)).filter_map(|c| c.ok()).collect();
            let w = if before.is_empty() { 0.0 } else { self.line(&before, size, weight, 6000.0).w };
            return if is_rtl(s) { self.line(s, size, weight, 6000.0).w - w } else { w };
        }
        x / self.scale
    }
}
