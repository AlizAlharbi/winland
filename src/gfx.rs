//! Tiny software rasterizer. Everything is drawn with signed distance fields into a
//! 32-bit buffer, so no GPU device (and none of its driver memory) is ever created.

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rgb(pub u8, pub u8, pub u8);

pub const WHITE: Rgb = Rgb(255, 255, 255);

impl Rgb {
    pub fn mix(self, o: Rgb, t: f32) -> Rgb {
        let f = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb(f(self.0, o.0), f(self.1, o.1), f(self.2, o.2))
    }
    pub fn luma(self) -> f32 {
        (0.2126 * self.0 as f32 + 0.7152 * self.1 as f32 + 0.0722 * self.2 as f32) / 255.0
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }
}

/// 8-bit coverage bitmap: a line of text or an icon.
#[derive(Default)]
pub struct Mask {
    pub w: i32,
    pub h: i32,
    pub data: Vec<u8>,
}

/// Decoded picture, 0x00RRGGBB with alpha in the top byte (not premultiplied).
#[derive(Clone, Default)]
pub struct Image {
    pub w: i32,
    pub h: i32,
    pub px: Vec<u32>,
}

impl Image {
    /// Copy scaled to exactly `w` x `h`, cropping the longer side.
    pub fn fit(&self, w: i32, h: i32) -> Image {
        let mut px = vec![0u32; (w * h) as usize];
        // Straight alpha survives: colors are stored next to their coverage.
        let k = (self.w as f32 / w as f32).min(self.h as f32 / h as f32);
        let (cx, cy) = (self.w as f32 / 2.0, self.h as f32 / 2.0);
        let taps = (k.ceil() as i32).clamp(1, 6);
        let get = |x: i32, y: i32| self.px[(y.clamp(0, self.h - 1) * self.w + x.clamp(0, self.w - 1)) as usize];
        for y in 0..h {
            for x in 0..w {
                let mut sum = [0f32; 4];
                for j in 0..taps {
                    for i in 0..taps {
                        let o = |i: i32| (i as f32 + 0.5) / taps as f32;
                        let u = (x as f32 + o(i) - w as f32 / 2.0) * k + cx - 0.5;
                        let v = (y as f32 + o(j) - h as f32 / 2.0) * k + cy - 0.5;
                        let (iu, iv) = (u.floor(), v.floor());
                        let (tu, tv) = (u - iu, v - iv);
                        for (dx, dy, f) in [
                            (0, 0, (1.0 - tu) * (1.0 - tv)),
                            (1, 0, tu * (1.0 - tv)),
                            (0, 1, (1.0 - tu) * tv),
                            (1, 1, tu * tv),
                        ] {
                            let p = get(iu as i32 + dx, iv as i32 + dy);
                            let a = (p >> 24) as f32 * f;
                            sum[0] += (p >> 16 & 255) as f32 * a;
                            sum[1] += (p >> 8 & 255) as f32 * a;
                            sum[2] += (p & 255) as f32 * a;
                            sum[3] += a;
                        }
                    }
                }
                if sum[3] > 0.0 {
                    let f = |v: f32| (v / sum[3] + 0.5) as u32;
                    let a = (sum[3] / (taps * taps) as f32 + 0.5) as u32;
                    px[(y * w + x) as usize] = a.min(255) << 24 | f(sum[0]) << 16 | f(sum[1]) << 8 | f(sum[2]);
                }
            }
        }
        Image { w, h, px }
    }

    /// Picks a lively color from the picture for accents. Buckets hues and
    /// weighs them by saturation, so a small vivid area beats a large grey one.
    pub fn accent(&self) -> Rgb {
        let mut bins = [[0f32; 4]; 12];
        let mut grey = [0f32; 2];
        for p in self.px.iter().step_by((self.px.len() / 2048).max(1)) {
            let (r, g, b) = ((p >> 16 & 255) as f32, (p >> 8 & 255) as f32, (p & 255) as f32);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let c = max - min;
            grey[0] += max;
            grey[1] += 1.0;
            if c < 24.0 || max < 50.0 {
                continue;
            }
            let h = if max == r {
                ((g - b) / c).rem_euclid(6.0)
            } else if max == g {
                (b - r) / c + 2.0
            } else {
                (r - g) / c + 4.0
            };
            let w = (c / max) * (c / max) * (max / 255.0);
            let bin = &mut bins[(h * 2.0) as usize % 12];
            bin[0] += r * w;
            bin[1] += g * w;
            bin[2] += b * w;
            bin[3] += w;
        }
        let best = bins.iter().max_by(|a, b| a[3].total_cmp(&b[3])).unwrap();
        if best[3] < grey[1] * 0.01 {
            return Rgb(214, 218, 226);
        }
        let c = [best[0] / best[3], best[1] / best[3], best[2] / best[3]];
        // Lift dark colors so they stay readable on the black body.
        let max = c[0].max(c[1]).max(c[2]);
        let k = 236.0 / max;
        let mut out = Rgb((c[0] * k) as u8, (c[1] * k) as u8, (c[2] * k) as u8);
        while out.luma() < 0.42 {
            out = out.mix(WHITE, 0.12);
        }
        out
    }
}

pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub stride: usize,
    /// Device pixels per layout unit.
    pub s: f32,
    /// Origin of the current group, in device pixels.
    pub ox: f32,
    pub oy: f32,
    /// Opacity of the current group.
    pub alpha: f32,
    /// Clip in device pixels: x0, y0, x1, y1.
    pub clip: [i32; 4],
    /// Width of a group that is laid out from right to left. Everything drawn in it
    /// takes the mirrored place, while the shapes themselves stay as they are.
    pub mirror: Option<f32>,
    pub look: Look,
}

/// What the island is made of.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Look {
    #[default]
    Black,
    Glass,
    /// Glass that bends light at its edge. The light follows the pointer: its place in
    /// device pixels, and how strong it is.
    Liquid { x: f32, y: f32, on: f32 },
}

impl Look {
    /// Brightness of the light in the glass at one point, `d` pixels outside the edge.
    fn light(self, x: f32, y: f32, d: f32, body: &Rect, rad: f32, s: f32) -> f32 {
        let line = (1.0 - (d + 0.7 * s).abs() / s.max(1.0)).clamp(0.0, 1.0);
        let down = ((y - body.y) / body.h).clamp(0.0, 1.0);
        let Look::Liquid { x: lx, y: ly, on } = self else {
            return line * (0.34 - 0.20 * down);
        };
        // Which way the edge faces here.
        let (dx, dy) = (x - body.cx(), y - body.cy());
        let (qx, qy) = (dx.abs() - body.w * 0.5 + rad, dy.abs() - body.h * 0.5 + rad);
        let (nx, ny) = if qx > 0.0 && qy > 0.0 {
            let l = (qx * qx + qy * qy).sqrt();
            (qx / l * dx.signum(), qy / l * dy.signum())
        } else if qx > qy {
            (dx.signum(), 0.0)
        } else {
            (0.0, dy.signum())
        };
        // Lit from the top left. Light that enters there leaves at the opposite side.
        let face = -0.5 * nx - 0.866 * ny;
        let spec = if face > 0.0 { face * face } else { 0.62 * face * face };
        // The lens: brightest at the edge, gone after a few pixels.
        let deep = (1.0 + d.min(0.0) / (13.0 * s)).clamp(0.0, 1.0);
        let lens = deep * deep * deep * (0.05 + 0.24 * spec);
        let near = if on > 0.0 {
            let r = ((x - lx).powi(2) + (y - ly).powi(2)).sqrt() / (90.0 * s);
            on * (1.0 - r).clamp(0.0, 1.0).powi(2)
        } else {
            0.0
        };
        (line * (0.16 + 0.62 * spec + 0.5 * near) + lens + deep * deep * 0.16 * near).min(1.0)
    }

    /// Whether the light at the pointer reaches this row.
    fn shines_at(self, y: f32, s: f32) -> bool {
        matches!(self, Look::Liquid { y: ly, on, .. } if on > 0.0 && (y - ly).abs() < 90.0 * s)
    }

    /// How much of the background the material itself hides.
    fn tint(self) -> f32 {
        match self {
            Look::Black => 1.0,
            Look::Glass => 0.62,
            Look::Liquid { .. } => 0.54,
        }
    }
}

#[inline(always)]
fn blend(d: &mut u32, c: Rgb, a: u32) {
    // a is 0..=256
    let ia = 256 - a;
    let rb = (*d & 0x00FF00FF) * ia + ((c.0 as u32) << 16 | c.2 as u32) * a;
    let g = (*d & 0x0000FF00) * ia + ((c.1 as u32) << 8) * a;
    // The top byte says how solid a pixel is on glass, see `solid`.
    *d = (*d & 0xFF000000) | ((rb >> 8) & 0x00FF00FF) | ((g >> 8) & 0x0000FF00);
}

/// Marks a pixel of a picture, so dark parts of it do not turn into glass.
#[inline(always)]
fn solid(d: &mut u32, a: u32) {
    let a = (*d >> 24).max(a.min(255));
    *d = (*d & 0x00FFFFFF) | a << 24;
}

/// Signed distance to a rounded box. `sq` bends the corner from a circle (0)
/// to a squircle (1).
#[inline(always)]
pub fn sd_rrect(px: f32, py: f32, r: &Rect, rad: f32, sq: f32) -> f32 {
    let qx = (px - r.cx()).abs() - r.w * 0.5 + rad;
    let qy = (py - r.cy()).abs() - r.h * 0.5 + rad;
    if qx <= 0.0 || qy <= 0.0 {
        return qx.max(qy) - rad;
    }
    let l2 = (qx * qx + qy * qy).sqrt();
    if sq > 0.0 {
        let l4 = (qx * qx * qx * qx + qy * qy * qy * qy).sqrt().sqrt();
        l2 + (l4 - l2) * sq - rad
    } else {
        l2 - rad
    }
}

fn sd_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let (wx, wy) = (px - a.0, py - a.1);
    let l = vx * vx + vy * vy;
    let t = if l > 0.0 { ((wx * vx + wy * vy) / l).clamp(0.0, 1.0) } else { 0.0 };
    let (dx, dy) = (wx - vx * t, wy - vy * t);
    (dx * dx + dy * dy).sqrt()
}

/// 4x4 ordered dither: keeps dark gradients free of banding.
const BAYER: [f32; 16] =
    [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];

impl<'a> Canvas<'a> {
    pub fn new(px: &'a mut [u32], stride: usize, w: i32, h: i32, s: f32) -> Self {
        Canvas { px, stride, s, ox: 0.0, oy: 0.0, alpha: 1.0, clip: [0, 0, w, h], mirror: None, look: Look::Black }
    }

    pub fn clear(&mut self, c: Rgb) {
        let v = (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32;
        let [x0, y0, x1, y1] = self.clip.map(|v| v as usize);
        for y in y0..y1 {
            self.px[y * self.stride + x0..y * self.stride + x1].fill(v);
        }
    }

    /// Runs `f` with the clip narrowed to a layout rectangle.
    pub fn clipped(&mut self, r: Rect, f: impl FnOnce(&mut Self)) {
        let old = self.clip;
        let d = self.dev(r);
        self.clip = [
            old[0].max(d.x.floor() as i32),
            old[1].max(d.y.floor() as i32),
            old[2].min((d.x + d.w).ceil() as i32),
            old[3].min((d.y + d.h).ceil() as i32),
        ];
        f(self);
        self.clip = old;
    }

    pub fn dev(&self, r: Rect) -> Rect {
        let r = match self.mirror {
            Some(w) => Rect { x: w - r.x - r.w, ..r },
            None => r,
        };
        Rect::new(r.x * self.s + self.ox, r.y * self.s + self.oy, r.w * self.s, r.h * self.s)
    }

    fn bounds(&self, d: &Rect, pad: f32) -> (i32, i32, i32, i32) {
        (
            ((d.x - pad).floor() as i32).max(self.clip[0]),
            ((d.y - pad).floor() as i32).max(self.clip[1]),
            ((d.x + d.w + pad).ceil() as i32).min(self.clip[2]),
            ((d.y + d.h + pad).ceil() as i32).min(self.clip[3]),
        )
    }

    pub fn rrect(&mut self, r: Rect, rad: f32, c: Rgb, a: f32) {
        let a = a * self.alpha;
        if a <= 0.002 || r.w <= 0.0 || r.h <= 0.0 {
            return;
        }
        let d = self.dev(r);
        let rad = (rad * self.s).min(d.w / 2.0).min(d.h / 2.0);
        let (x0, y0, x1, y1) = self.bounds(&d, 0.0);
        let full = (a * 256.0) as u32;
        // On glass a white button has to stay whole under its dark icon.
        let solid_a = if self.look != Look::Black && a > 0.8 && c.luma() > 0.8 { 255.0 } else { 0.0 };
        for y in y0..y1 {
            let fy = y as f32 + 0.5;
            let straight = fy - 0.5 >= d.y + rad && fy + 0.5 <= d.y + d.h - rad;
            let edge = if straight { 1.0 } else { rad.max(1.0) };
            let (ix0, ix1) = ((d.x + edge).ceil(), (d.x + d.w - edge).floor());
            let inner_full = fy - 0.5 >= d.y && fy + 0.5 <= d.y + d.h;
            let row = &mut self.px[y as usize * self.stride..][..self.stride];
            let mut x = x0;
            while x < x1 {
                let fx = x as f32 + 0.5;
                if inner_full && fx - 0.5 >= ix0 && fx + 0.5 <= ix1 {
                    let end = (ix1 as i32).min(x1);
                    for p in &mut row[x as usize..end as usize] {
                        blend(p, c, full);
                        *p |= (solid_a as u32) << 24;
                    }
                    x = end;
                    continue;
                }
                let cov = (0.5 - sd_rrect(fx, fy, &d, rad, 0.0)).clamp(0.0, 1.0);
                if cov > 0.0 {
                    blend(&mut row[x as usize], c, (cov * a * 256.0) as u32);
                    if solid_a > 0.0 {
                        solid(&mut row[x as usize], (cov * solid_a) as u32);
                    }
                }
                x += 1;
            }
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, r: f32, c: Rgb, a: f32) {
        self.rrect(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0), r, c, a);
    }

    /// Circular arc starting at 12 o'clock. `t` is the fraction drawn, clockwise.
    pub fn ring(&mut self, cx: f32, cy: f32, r: f32, width: f32, t: f32, c: Rgb, a: f32) {
        let a = a * self.alpha;
        if a <= 0.002 || t <= 0.0 {
            return;
        }
        let d = self.dev(Rect::new(cx - r, cy - r, r * 2.0, r * 2.0));
        let (dcx, dcy, dr, hw) = (d.cx(), d.cy(), r * self.s, width * self.s / 2.0);
        let end = t.min(1.0) * std::f32::consts::TAU;
        let cap = (dcx + end.sin() * dr, dcy - end.cos() * dr);
        let (x0, y0, x1, y1) = self.bounds(&d, hw + 1.0);
        for y in y0..y1 {
            for x in x0..x1 {
                let (px, py) = (x as f32 + 0.5 - dcx, y as f32 + 0.5 - dcy);
                let len = (px * px + py * py).sqrt();
                let mut sd = (len - dr).abs() - hw;
                if sd > 0.5 {
                    continue;
                }
                if t < 1.0 && px.atan2(-py).rem_euclid(std::f32::consts::TAU) > end {
                    let d0 = (px * px + (py + dr) * (py + dr)).sqrt();
                    let (ex, ey) = (px + dcx - cap.0, py + dcy - cap.1);
                    sd = d0.min((ex * ex + ey * ey).sqrt()) - hw;
                }
                let cov = (0.5 - sd).clamp(0.0, 1.0);
                if cov > 0.0 {
                    blend(&mut self.px[y as usize * self.stride + x as usize], c, (cov * a * 256.0) as u32);
                }
            }
        }
    }

    /// Soft round light, dithered.
    pub fn glow(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, c: Rgb, a: f32) {
        let a = a * self.alpha;
        if a <= 0.002 {
            return;
        }
        let d = self.dev(Rect::new(cx - rx, cy - ry, rx * 2.0, ry * 2.0));
        let (x0, y0, x1, y1) = self.bounds(&d, 0.0);
        let (ix, iy) = (2.0 / d.w, 2.0 / d.h);
        let col = [c.0 as f32 * a, c.1 as f32 * a, c.2 as f32 * a];
        if x1 <= x0 {
            return;
        }
        for y in y0..y1 {
            let v = (y as f32 + 0.5 - d.cy()) * iy;
            let vv = 1.0 - v * v;
            if vv <= 0.0 {
                continue;
            }
            let noise: [f32; 4] = std::array::from_fn(|i| BAYER[(y as usize & 3) * 4 + i] / 16.0);
            let row = &mut self.px[y as usize * self.stride..][x0 as usize..x1 as usize];
            // Branch free, so the compiler turns it into SIMD.
            for (i, p) in row.iter_mut().enumerate() {
                let u = ((x0 + i as i32) as f32 + 0.5 - d.cx()) * ix;
                let q = (vv - u * u).max(0.0);
                let k = q * q;
                let n = noise[(x0 as usize + i) & 3];
                // Safe: the value is always between 0 and 255.
                let add = |v: u32, c: f32| unsafe {
                    ((v & 255) as i32 as f32 + c * k + n).min(255.0).to_int_unchecked::<i32>() as u32
                };
                *p = (*p & 0xFF000000) | add(*p >> 16, col[0]) << 16 | add(*p >> 8, col[1]) << 8 | add(*p, col[2]);
            }
        }
    }

    /// Draws a coverage bitmap with its top left corner at a layout position.
    /// Fractional offsets are filtered, so text glides instead of jittering.
    pub fn mask(&mut self, m: &Mask, x: f32, y: f32, c: Rgb, a: f32) {
        self.mask_fade(m, x, y, c, a, f32::INFINITY)
    }

    /// Like `mask`, and fades the last few pixels out before `max_w` layout units.
    pub fn mask_fade(&mut self, m: &Mask, x: f32, y: f32, c: Rgb, a: f32, max_w: f32) {
        let a = a * self.alpha;
        if a <= 0.002 || m.w == 0 {
            return;
        }
        let x = self.mirror.map_or(x, |w| w - x - m.w as f32 / self.s);
        let (fx, fy) = (x * self.s + self.ox, y * self.s + self.oy);
        let (mut ix, mut iy) = (fx.floor(), fy.floor());
        let (mut tx, mut ty) = (fx - ix, fy - iy);
        for (i, t) in [(&mut ix, &mut tx), (&mut iy, &mut ty)] {
            if *t > 0.94 {
                *i += 1.0;
                *t = 0.0;
            } else if *t < 0.06 {
                *t = 0.0;
            }
        }
        let (ix, iy) = (ix as i32, iy as i32);
        let limit = max_w * self.s;
        let fade = 14.0 * self.s;
        let exact = tx == 0.0 && ty == 0.0;
        let k = a * 256.0 / 255.0;
        let at = |x: i32, y: i32| {
            if x < 0 || y < 0 || x >= m.w || y >= m.h { 0.0 } else { m.data[(y * m.w + x) as usize] as f32 }
        };
        let x_end = (ix + m.w + 1).min(self.clip[2]).min((ix as f32 + limit.min(1e6)) as i32);
        for y in iy.max(self.clip[1])..(iy + m.h + 1).min(self.clip[3]) {
            for x in ix.max(self.clip[0])..x_end {
                let (u, v) = (x - ix, y - iy);
                let mut cov = if exact {
                    at(u, v)
                } else {
                    let top = at(u - 1, v - 1) * tx + at(u, v - 1) * (1.0 - tx);
                    let bot = at(u - 1, v) * tx + at(u, v) * (1.0 - tx);
                    top * ty + bot * (1.0 - ty)
                };
                if cov <= 0.0 {
                    continue;
                }
                if m.w as f32 > limit {
                    cov *= ((limit - u as f32) / fade).clamp(0.0, 1.0);
                }
                blend(&mut self.px[y as usize * self.stride + x as usize], c, (cov * k) as u32);
            }
        }
    }

    /// Picture with rounded corners. It must already have its final size, see `Image::fit`.
    pub fn image(&mut self, img: &Image, r: Rect, rad: f32, a: f32) {
        let a = a * self.alpha;
        if a <= 0.002 || img.w == 0 || img.h == 0 {
            return;
        }
        let mut d = self.dev(r);
        let rad = (rad * self.s).min(d.w / 2.0);
        {
            (d.x, d.y, d.w, d.h) = (d.x.round(), d.y.round(), img.w as f32, img.h as f32);
            let (x0, y0, x1, y1) = self.bounds(&d, 0.0);
            for y in y0..y1 {
                let src = &img.px[((y - d.y as i32) * img.w) as usize..][..img.w as usize];
                for x in x0..x1 {
                    let p = src[(x - d.x as i32) as usize];
                    let cov = if rad > 0.0 { (0.5 - sd_rrect(x as f32 + 0.5, y as f32 + 0.5, &d, rad, 0.0)).clamp(0.0, 1.0) } else { 1.0 };
                    let a = cov * a * (p >> 24) as f32 / 255.0;
                    let c = Rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
                    let p = &mut self.px[y as usize * self.stride + x as usize];
                    blend(p, c, (a * 256.0) as u32);
                    solid(p, (a * 256.0) as u32);
                }
            }
        }
    }

    /// Picture at any size with quick filtering, for covers in flight.
    pub fn image_free(&mut self, img: &Image, r: Rect, rad: f32) {
        let d = self.dev(r);
        if img.w < 2 || img.h < 2 || d.w < 1.0 {
            return;
        }
        let rad = (rad * self.s).min(d.w / 2.0);
        let (x0, y0, x1, y1) = self.bounds(&d, 0.0);
        let (kx, ky) = (img.w as f32 / d.w, img.h as f32 / d.h);
        for y in y0..y1 {
            let v = ((y as f32 + 0.5 - d.y) * ky - 0.5).clamp(0.0, img.h as f32 - 1.001);
            let (iv, tv) = (v as usize, ((v - v.floor()) * 256.0) as u32);
            for x in x0..x1 {
                let cov = (0.5 - sd_rrect(x as f32 + 0.5, y as f32 + 0.5, &d, rad, 0.0)).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let u = ((x as f32 + 0.5 - d.x) * kx - 0.5).clamp(0.0, img.w as f32 - 1.001);
                let (iu, tu) = (u as usize, ((u - u.floor()) * 256.0) as u32);
                let at = iv * img.w as usize + iu;
                let q = [img.px[at], img.px[at + 1], img.px[at + img.w as usize], img.px[at + img.w as usize + 1]];
                let ch = |s: u32| {
                    let g = |p: u32| p >> s & 255;
                    let a = g(q[0]) * (256 - tu) + g(q[1]) * tu;
                    let b = g(q[2]) * (256 - tu) + g(q[3]) * tu;
                    ((a * (256 - tv) + b * tv) >> 16) as u8
                };
                let c = Rgb(ch(16), ch(8), ch(0));
                let p = &mut self.px[y as usize * self.stride + x as usize];
                blend(p, c, (cov * 256.0) as u32);
                solid(p, (cov * 256.0) as u32);
            }
        }
    }

    /// Cuts the finished content to the island's outline and adds shadow and rim.
    /// `bubble` is the detached second activity; the two outlines flow into each
    /// other like liquid while they are close.
    pub fn finish(&mut self, body: Rect, rad: f32, sq: f32, bubble: Option<(f32, f32, f32)>, goo: f32, shadow: f32) {
        let s = self.s;
        let goo = (goo * s).max(0.01);
        let blur = 20.0 * s;
        let rim_w = 1.0 * s.max(1.0);
        let rad = rad.min(body.h / 2.0).min(body.w / 2.0);
        let [cx0, cy0, cx1, cy1] = self.clip;
        // Between the corners the outline is a straight line, and so is its shadow.
        // On glass, light parts are solid and dark parts show the blurred background.
        let (glass, tint) = (self.look != Look::Black, self.look.tint());
        let base = (tint * 255.0) as u32;
        let lens = if let Look::Liquid { .. } = self.look { 13.0 * s } else { 0.0 };
        // How far the light at the edge reaches into the glass.
        let lit = lens.max(0.7 * s + s.max(1.0));
        let see = |p: &mut u32| {
            let v = *p;
            let a = base.max(v >> 24).max(v >> 16 & 255).max(v >> 8 & 255).max(v & 255);
            *p = (v & 0x00FFFFFF) | a << 24;
        };
        let flat = (
            (body.x + rad).ceil() as i32,
            ((body.x + body.w - rad).floor()).min(bubble.map_or(f32::MAX, |b| b.0 - b.2 - blur - goo)) as i32,
        );
        for y in cy0..cy1 {
            let fy = y as f32 + 0.5;
            let row = &mut self.px[y as usize * self.stride..][..self.stride];
            let dy = (body.y - fy).max(fy - body.y - body.h);
            // Lit from above: the rim fades towards the bottom edge.
            let rim = 0.17 - 0.09 * ((fy - body.y) / body.h).clamp(0.0, 1.0);
            let edge = lens.max(3.0);
            let straight = fy > body.y + rad.max(edge) && fy < body.y + body.h - rad.max(edge);
            let inside_y = fy > body.y + edge && fy < body.y + body.h - edge;
            let pad = if straight { edge } else { rad.max(edge) };
            let (ix0, ix1) = if inside_y {
                ((body.x + pad).ceil() as i32, (body.x + body.w - pad).floor() as i32)
            } else {
                (0, 0)
            };
            let mut x = cx0;
            while x < cx1 {
                if x >= ix0 && x < ix1 {
                    let end = ix1.min(cx1);
                    let part = &mut row[x as usize..end as usize];
                    if glass {
                        part.iter_mut().for_each(see);
                    } else {
                        part.iter_mut().for_each(|p| *p |= 0xFF000000);
                    }
                    x = end;
                    continue;
                }
                if dy > 1.0 + rim_w && x >= flat.0 && x < flat.1 {
                    let t = (1.0 - dy / blur).clamp(0.0, 1.0);
                    let end = flat.1.min(cx1);
                    row[x as usize..end as usize].fill(((shadow * t * t * t * 255.0) as u32) << 24);
                    x = end;
                    continue;
                }
                let fx = x as f32 + 0.5;
                if glass && x >= flat.0 && x < flat.1 && !self.look.shines_at(fy, s) {
                    // Along the straight top and bottom edge the light is the same everywhere.
                    let end = flat.1.min(cx1);
                    let cov = (0.5 - dy).clamp(0.0, 1.0);
                    let light = self.look.light(body.cx(), fy, dy, &body, rad, s);
                    let t = (1.0 - dy.max(0.0) / blur).clamp(0.0, 1.0);
                    let k = ((1.0 - light) * cov * 256.0) as u32;
                    let add = (255.0 * light * cov) as u32;
                    let out = ((1.0 - cov) * shadow * t * t * t * 255.0) as u32;
                    for p in &mut row[x as usize..end as usize] {
                        see(p);
                        let v = *p;
                        let rb = ((v & 0x00FF00FF) * k >> 8 & 0x00FF00FF) + (add << 16 | add);
                        let ag = ((v >> 8 & 0x00FF00FF) * k >> 8 & 0x00FF00FF) + (add << 16 | add);
                        *p = (rb | ag << 8) + (out << 24);
                    }
                    x = end;
                    continue;
                }
                let mut d = sd_rrect(fx, fy, &body, rad, sq);
                if let Some((bx, by, br)) = bubble {
                    let e = ((fx - bx).powi(2) + (fy - by).powi(2)).sqrt() - br;
                    let h = (goo - (d - e).abs()).max(0.0) / goo;
                    d = d.min(e) - h * h * goo * 0.25;
                }
                let p = &mut row[x as usize];
                if d >= 0.5 {
                    // Only the shadow reaches this far.
                    let t = (1.0 - d / blur).clamp(0.0, 1.0);
                    *p = ((shadow * t * t * t * 255.0) as u32) << 24;
                } else if glass && d <= -lit {
                    see(p);
                } else if glass {
                    see(p);
                    let v = *p;
                    let a = (v >> 24) as f32 / 255.0;
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    let light = self.look.light(fx, fy, d, &body, rad, s);
                    let t = (1.0 - d.max(0.0) / blur).clamp(0.0, 1.0);
                    let out = (1.0 - cov) * shadow * t * t * t;
                    // Light covers what is under it: white with its own opacity.
                    let k = (1.0 - light) * cov;
                    let f = |v: u32| (((v & 255) as f32) * k + 255.0 * light * cov) as u32;
                    let alpha = ((a * k + light * cov + out) * 255.0).min(255.0) as u32;
                    *p = alpha << 24 | f(v >> 16).min(alpha) << 16 | f(v >> 8).min(alpha) << 8 | f(v).min(alpha);
                } else if d < -rim_w - 0.5 {
                    *p |= 0xFF000000;
                } else {
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    let t = (1.0 - d.max(0.0) / blur).clamp(0.0, 1.0);
                    let sh = shadow * t * t * t;
                    let a = cov + (1.0 - cov) * sh;
                    if a <= 0.002 {
                        *p = 0;
                    } else {
                        let r = rim * (1.0 - ((d + rim_w * 0.5).abs() / rim_w)).clamp(0.0, 1.0);
                        let f = |v: u32| (((v & 255) as f32 + (255.0 - (v & 255) as f32) * r) * cov) as u32;
                        *p = ((a * 255.0) as u32) << 24 | f(*p >> 16) << 16 | f(*p >> 8) << 8 | f(*p);
                    }
                }
                x += 1;
            }
        }
    }
}

/// Icon in a 24 x 24 box. Commands: `M x y`, `L x y`, `Z`, `C x1 y1 x2 y2 x y`,
/// `O cx cy r` (circle), `A cx cy r from to` (arc, degrees, clockwise from 3 o'clock).
/// A leading `F` fills the shape, otherwise it is stroked with round ends.
pub fn icon_mask(def: &str, size: f32) -> Mask {
    let n = size.ceil().max(1.0) as i32;
    let k = size / 24.0;
    let mut out = Mask { w: n, h: n, data: vec![0; (n * n) as usize] };
    for part in def.split('|') {
        let (fill, body) = match part.strip_prefix('F') {
            Some(b) => (true, b),
            None => (false, part),
        };
        let mut paths: Vec<Vec<(f32, f32)>> = vec![];
        let mut t = body.split_whitespace();
        while let Some(cmd) = t.next() {
            let mut num = || t.next().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
            match cmd {
                "M" => paths.push(vec![(num(), num())]),
                "L" => paths.last_mut().unwrap().push((num(), num())),
                "C" => {
                    let p = paths.last_mut().unwrap();
                    let a = *p.last().unwrap();
                    let (b, c, d) = ((num(), num()), (num(), num()), (num(), num()));
                    for i in 1..=12 {
                        let u = i as f32 / 12.0;
                        let v = 1.0 - u;
                        let f = |a: f32, b: f32, c: f32, d: f32| {
                            v * v * v * a + 3.0 * v * v * u * b + 3.0 * v * u * u * c + u * u * u * d
                        };
                        p.push((f(a.0, b.0, c.0, d.0), f(a.1, b.1, c.1, d.1)));
                    }
                }
                "O" | "A" => {
                    let (cx, cy, r) = (num(), num(), num());
                    let (from, to) = if cmd == "O" { (0.0, 360.0) } else { (num(), num()) };
                    let steps = 28;
                    paths.push(
                        (0..=steps)
                            .map(|i| {
                                let a = (from + (to - from) * i as f32 / steps as f32).to_radians();
                                (cx + a.cos() * r, cy + a.sin() * r)
                            })
                            .collect(),
                    );
                }
                "Z" => {
                    let p = paths.last_mut().unwrap();
                    let f = p[0];
                    p.push(f);
                }
                _ => {}
            }
        }
        let half = 0.9 * k;
        for y in 0..n {
            for x in 0..n {
                let (px, py) = ((x as f32 + 0.5) / k, (y as f32 + 0.5) / k);
                let mut d = f32::MAX;
                let mut inside = false;
                for p in &paths {
                    for w in p.windows(2) {
                        d = d.min(sd_segment(px, py, w[0], w[1]));
                        let (a, b) = (w[0], w[1]);
                        if fill && (a.1 > py) != (b.1 > py) && px < (b.0 - a.0) * (py - a.1) / (b.1 - a.1) + a.0 {
                            inside = !inside;
                        }
                    }
                }
                let d = d * k;
                // Filled shapes get slightly rounded corners from the extra radius.
                let sd = if fill { (if inside { -d } else { d }) - 0.7 * k } else { d - half };
                let c = ((0.5 - sd).clamp(0.0, 1.0) * 255.0) as u8;
                let o = &mut out.data[(y * n + x) as usize];
                *o = (*o).max(c);
            }
        }
    }
    out
}

/// Damped spring. Settles exactly on its target, so animation always ends.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub v: f32,
    pub to: f32,
    vel: f32,
    freq: f32,
    damp: f32,
    eps: f32,
}

impl Spring {
    pub const fn new(v: f32, freq: f32, damp: f32, eps: f32) -> Self {
        Spring { v, to: v, vel: 0.0, freq, damp, eps }
    }
    pub fn snap(&mut self, v: f32) {
        self.v = v;
        self.to = v;
        self.vel = 0.0;
    }
    pub fn tune(&mut self, freq: f32, damp: f32) {
        self.freq = freq;
        self.damp = damp;
    }
    pub fn done(&self) -> bool {
        self.v == self.to && self.vel == 0.0
    }
    pub fn step(&mut self, dt: f32) -> bool {
        if self.done() {
            return false;
        }
        let w = self.freq;
        // Small fixed substeps keep it stable at any refresh rate.
        let n = (dt / 0.004).ceil().max(1.0);
        let h = dt / n;
        for _ in 0..n as i32 {
            let acc = w * w * (self.to - self.v) - 2.0 * self.damp * w * self.vel;
            self.vel += acc * h;
            self.v += self.vel * h;
        }
        if (self.v - self.to).abs() < self.eps && self.vel.abs() < self.eps * w {
            self.v = self.to;
            self.vel = 0.0;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_always_settles() {
        for (f, z) in [(9.0, 0.6), (22.0, 0.78), (40.0, 1.0)] {
            for dt in [0.002, 0.0069, 0.0167, 0.05] {
                let mut s = Spring::new(0.0, f, z, 0.1);
                s.to = 400.0;
                let mut t = 0.0;
                while s.step(dt) {
                    t += dt;
                    assert!(t < 4.0, "freq {f} damp {z} dt {dt} never settles");
                }
                assert_eq!(s.v, 400.0);
            }
        }
    }

    #[test]
    fn drawing_never_leaves_the_buffer() {
        let mut px = vec![0u32; 64 * 40];
        let mut c = Canvas::new(&mut px, 64, 60, 40, 1.5);
        for o in [-500.0, -20.5, 0.0, 33.3, 900.0] {
            (c.ox, c.oy) = (o, o / 2.0);
            c.rrect(Rect::new(-5.0, -5.0, 200.0, 90.0), 12.0, WHITE, 0.5);
            c.ring(10.0, 10.0, 30.0, 3.0, 0.7, WHITE, 1.0);
            c.glow(0.0, 0.0, 80.0, 80.0, WHITE, 0.4);
            c.mask(&icon_mask("M 2 2 L 22 22", 30.0), 3.3, 4.7, WHITE, 1.0);
            c.image(&Image { w: 2, h: 3, px: vec![0xFFFF0000; 6] }.fit(60, 60), Rect::new(1.0, 1.0, 40.0, 40.0), 9.0, 1.0);
        }
        c.finish(Rect::new(10.0, 5.0, 30.0, 20.0), 10.0, 0.5, Some((50.0, 15.0, 8.0)), 13.0, 0.4);
        // The unused stride columns stay untouched.
        assert!((0..40).all(|y| c.px[y * 64 + 62] == 0));
    }

    #[test]
    fn output_is_premultiplied() {
        let body = Rect::new(20.0, 10.0, 40.0, 30.0);
        for look in [Look::Black, Look::Glass, Look::Liquid { x: 30.0, y: 12.0, on: 1.0 }] {
            for (col, drop) in [(WHITE, None), (Rgb(8, 8, 10), Some((66.0, 20.0, 8.0)))] {
                let mut px = vec![0u32; 80 * 50];
                let mut c = Canvas::new(&mut px, 80, 80, 50, 1.0);
                c.look = look;
                c.clear(col);
                c.rrect(Rect::new(22.0, 12.0, 20.0, 10.0), 3.0, WHITE, 0.9);
                c.finish(body, 15.0, 0.0, drop, 6.0, 0.5);
                let dark = px[30 * 80 + 40] >> 24;
                assert!(px.iter().all(|p| [16, 8, 0].iter().all(|s| (p >> s & 255) <= p >> 24)), "{look:?}");
                assert_eq!(dark < 200, look != Look::Black && col != WHITE, "{look:?}");
            }
        }
    }

    #[test]
    fn accent_is_readable_on_black() {
        for p in [0xFF000000u32, 0xFF101040, 0xFF400000, 0xFFFFFFFF, 0xFF0000FF] {
            let i = Image { w: 8, h: 8, px: vec![p; 64] };
            assert!(i.accent().luma() > 0.35);
        }
    }
}
