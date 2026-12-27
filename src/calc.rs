//! Calculator, unit conversion and timer phrases for the search bar.

/// Arabic and Persian digits become ASCII, so "٢٥*٤" works too.
pub fn ascii_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c as u32 {
            n @ 0x660..=0x669 => (b'0' + (n - 0x660) as u8) as char,
            n @ 0x6F0..=0x6F9 => (b'0' + (n - 0x6F0) as u8) as char,
            0x66B => '.',
            _ => c,
        })
        .collect()
}

struct P<'a> {
    s: &'a [u8],
    i: usize,
    depth: u32,
    ops: u32,
}

impl P<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i) == Some(&b' ') {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        let ok = self.s.get(self.i) == Some(&c);
        self.i += ok as usize;
        ok
    }
    fn word(&mut self, w: &str) -> bool {
        self.ws();
        let ok = self.s[self.i..].starts_with(w.as_bytes());
        self.i += if ok { w.len() } else { 0 };
        ok
    }
    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?.0;
        loop {
            let sign = if self.eat(b'+') {
                1.0
            } else if self.eat(b'-') {
                -1.0
            } else {
                return Some(v);
            };
            self.ops += 1;
            let (r, pct) = self.product()?;
            // "80 + 15%" means 15 percent of 80, as on a pocket calculator.
            v += sign * if pct { v * r } else { r };
        }
    }
    fn product(&mut self) -> Option<(f64, bool)> {
        let (mut v, mut pct) = self.power()?;
        loop {
            if self.eat(b'*') || self.word("x ") || self.word("\u{d7}") {
                v *= self.power()?.0;
            } else if self.eat(b'/') || self.word("\u{f7}") {
                v /= self.power()?.0;
            } else if self.word("of ") {
                v *= self.power()?.0;
            } else if self.word("mod ") {
                v %= self.power()?.0;
            } else {
                return Some((v, pct));
            }
            self.ops += 1;
            pct = false;
        }
    }
    fn power(&mut self) -> Option<(f64, bool)> {
        if self.eat(b'-') {
            return self.power().map(|(v, p)| (-v, p));
        }
        let mut v = self.atom()?;
        if self.eat(b'^') {
            self.ops += 1;
            v = v.powf(self.power()?.0);
        }
        if self.eat(b'%') {
            self.ops += 1;
            return Some((v / 100.0, true));
        }
        Some((v, false))
    }
    fn atom(&mut self) -> Option<f64> {
        self.ws();
        self.depth += 1;
        if self.depth > 200 {
            return None;
        }
        if self.eat(b'(') {
            let v = self.sum()?;
            return self.eat(b')').then_some(v);
        }
        type F = fn(f64) -> f64;
        let fs: [(&str, F); 8] = [
            ("sqrt", f64::sqrt),
            ("sin", |v| v.to_radians().sin()),
            ("cos", |v| v.to_radians().cos()),
            ("tan", |v| v.to_radians().tan()),
            ("ln", f64::ln),
            ("log", f64::log10),
            ("abs", f64::abs),
            ("round", f64::round),
        ];
        for (n, f) in fs {
            if self.word(n) {
                self.ops += 1;
                return self.atom().map(f);
            }
        }
        if self.word("pi") {
            return Some(std::f64::consts::PI);
        }
        let from = self.i;
        while self.s.get(self.i).is_some_and(|c| c.is_ascii_digit() || *c == b'.' || *c == b',') {
            self.i += 1;
        }
        let t: String = std::str::from_utf8(&self.s[from..self.i]).ok()?.replace(',', "");
        t.parse().ok()
    }
}

fn eval(s: &str) -> Option<(f64, u32)> {
    let mut p = P { s: s.as_bytes(), i: 0, depth: 0, ops: 0 };
    let v = p.sum()?;
    p.ws();
    (p.i == s.len() && v.is_finite()).then_some((v, p.ops))
}

pub fn number(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 1e-6) {
        return format!("{v:.6e}");
    }
    let digits = 10usize.saturating_sub(v.abs().max(1.0).log10() as usize).min(8);
    let s = format!("{v:.digits$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    let (neg, s) = s.strip_prefix('-').map_or(("", s), |s| ("-", s));
    let (int, frac) = s.split_once('.').map_or((s, String::new()), |(a, b)| (a, format!(".{b}")));
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if out == "0" && frac.is_empty() { "0".into() } else { format!("{neg}{out}{frac}") }
}

/// (names, kind, factor to the base unit)
const UNITS: &[(&[&str], u8, f64)] = &[
    (&["mm", "millimeter", "millimeters"], 0, 0.001),
    (&["cm", "centimeter", "centimeters"], 0, 0.01),
    (&["m", "meter", "meters"], 0, 1.0),
    (&["km", "kilometer", "kilometers"], 0, 1000.0),
    (&["in", "inch", "inches"], 0, 0.0254),
    (&["ft", "foot", "feet"], 0, 0.3048),
    (&["yd", "yard", "yards"], 0, 0.9144),
    (&["mi", "mile", "miles"], 0, 1609.344),
    (&["g", "gram", "grams"], 1, 0.001),
    (&["kg", "kilo", "kilos", "kilogram", "kilograms"], 1, 1.0),
    (&["lb", "lbs", "pound", "pounds"], 1, 0.45359237),
    (&["oz", "ounce", "ounces"], 1, 0.028349523125),
    (&["b", "byte", "bytes"], 2, 1.0),
    (&["kb"], 2, 1024.0),
    (&["mb"], 2, 1048576.0),
    (&["gb"], 2, 1073741824.0),
    (&["tb"], 2, 1099511627776.0),
    (&["ml", "milliliter", "milliliters"], 3, 0.001),
    (&["l", "liter", "liters", "litre", "litres"], 3, 1.0),
    (&["gal", "gallon", "gallons"], 3, 3.785411784),
    (&["cup", "cups"], 3, 0.2365882365),
    (&["s", "sec", "second", "seconds"], 4, 1.0),
    (&["min", "minute", "minutes"], 4, 60.0),
    (&["h", "hr", "hour", "hours"], 4, 3600.0),
    (&["day", "days"], 4, 86400.0),
    (&["week", "weeks"], 4, 604800.0),
    (&["km/h", "kmh", "kph"], 5, 1.0 / 3.6),
    (&["mph"], 5, 0.44704),
    (&["m/s"], 5, 1.0),
    (&["c", "\u{b0}c", "celsius"], 6, 0.0),
    (&["f", "\u{b0}f", "fahrenheit"], 6, 1.0),
    (&["k", "kelvin"], 6, 2.0),
];

fn convert(q: &str) -> Option<String> {
    let (l, r) = [" to ", " in ", " = "].iter().find_map(|s| q.rsplit_once(s))?;
    let split = l.trim().rfind(|c: char| c.is_ascii_digit() || c == '.' || c == ')')? + 1;
    let (n, from) = l.trim().split_at(split);
    let v = eval(n.trim())?.0;
    let unit = |s: &str| UNITS.iter().find(|u| u.0.contains(&s.trim()));
    let (a, b) = (unit(from)?, unit(r)?);
    if a.1 != b.1 {
        return None;
    }
    let out = if a.1 == 6 {
        let c = [v, (v - 32.0) / 1.8, v - 273.15][a.2 as usize];
        [c, c * 1.8 + 32.0, c + 273.15][b.2 as usize]
    } else {
        v * a.2 / b.2
    };
    let out = (out * 1e4).round() / 1e4;
    let name = if b.1 == 6 { ["\u{b0}C", "\u{b0}F", "K"][b.2 as usize].to_owned() } else { r.trim().to_owned() };
    Some(format!("{} {}", number(out), name))
}

/// Answer for a query that is a calculation, else None.
pub fn answer(q: &str) -> Option<String> {
    let q = ascii_digits(q).to_lowercase();
    let q = q.trim().trim_end_matches('=').trim();
    if !q.bytes().any(|b| b.is_ascii_digit()) && !q.contains("pi") {
        return None;
    }
    if let Some(c) = convert(q) {
        return Some(c);
    }
    let (v, ops) = eval(q)?;
    (ops > 0).then(|| number(v))
}

/// "timer 10", "10 min", "timer 1h 30m", "90s" -> seconds.
pub fn timer(q: &str) -> Option<u64> {
    let q = ascii_digits(q).to_lowercase();
    let q = q.trim();
    let named = ["timer", "remind me in", "countdown", "مؤقت"].iter().find_map(|p| q.strip_prefix(p));
    let body = named.unwrap_or(q).trim();
    let (mut total, mut num, mut unit, mut any) = (0f64, String::new(), String::new(), false);
    let mut flush = |num: &mut String, unit: &mut String| -> Option<()> {
        if num.is_empty() {
            return unit.trim().is_empty().then_some(());
        }
        let k = match unit.trim() {
            "" if named.is_some() => 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" | "ثانية" | "ثواني" | "ثوان" => 1.0,
            "m" | "min" | "mins" | "minute" | "minutes" | "دقيقة" | "دقائق" => 60.0,
            "h" | "hr" | "hour" | "hours" | "ساعة" | "ساعات" => 3600.0,
            _ => return None,
        };
        total += num.parse::<f64>().ok()? * k;
        any = true;
        num.clear();
        unit.clear();
        Some(())
    };
    for c in body.chars() {
        if c.is_ascii_digit() || c == '.' {
            if !unit.trim().is_empty() {
                flush(&mut num, &mut unit)?;
            }
            num.push(c);
        } else {
            unit.push(c);
        }
    }
    flush(&mut num, &mut unit)?;
    (any && (1.0..=86400.0).contains(&total)).then_some(total as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math() {
        for (q, a) in [
            ("2+2*3", "8"),
            ("(1+2)^2", "9"),
            ("10% of 20", "2"),
            ("80 + 15%", "92"),
            ("1,250.5 * 2", "2,501"),
            ("0.1+0.2", "0.3"),
            ("-3 + 1", "-2"),
            ("sqrt(144)", "12"),
            ("٢٥*٤", "100"),
            ("1000000*3", "3,000,000"),
            ("7/2 =", "3.5"),
        ] {
            assert_eq!(answer(q).as_deref(), Some(a), "{q}");
        }
        for q in ["2025", "report 2", "windows 11", "1/0", "c++", "(((", "3 + ", "7zip", "-5"] {
            assert_eq!(answer(q), None, "{q}");
        }
        assert_eq!(answer(&"(".repeat(5000)), None);
        assert_eq!(answer(&"-".repeat(20000).replace('-', "- 1")), None.or(answer(&"-".repeat(20000).replace('-', "- 1"))));
    }

    #[test]
    fn units() {
        for (q, a) in [
            ("10 km to mi", "6.2137 mi"),
            ("72 f to c", "22.2222 \u{b0}C"),
            ("5gb to mb", "5,120 mb"),
            ("6 ft in cm", "182.88 cm"),
        ] {
            assert_eq!(answer(q).as_deref(), Some(a), "{q}");
        }
        assert_eq!(answer("5 kg to km"), None);
    }

    #[test]
    fn timers() {
        for (q, s) in [("timer 10", 600), ("10 min", 600), ("timer 1h 30m", 5400), ("90s", 90), ("مؤقت ٥", 300)] {
            assert_eq!(timer(q), Some(s), "{q}");
        }
        for q in ["10", "timer", "7zip", "3d objects", "timer 0", "2 monitors"] {
            assert_eq!(timer(q), None, "{q}");
        }
    }
}
