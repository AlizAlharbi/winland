//! The optional parts that go online. Each is off until the user turns it on or asks,
//! and each runs on a short-lived worker thread.

use crate::event::*;
use crate::sys;
use serde_json::Value;

fn json(host: &str, path: &str) -> Option<Value> {
    match sys::https("GET", host, path, None)? {
        (200, b) => serde_json::from_slice(&b).ok(),
        _ => None,
    }
}

// ---- weather, from Open-Meteo --------------------------------------------------

/// Finds a place by name: its proper name and "latitude,longitude,country".
pub fn find_place(name: &str) -> Option<(String, String)> {
    let v = json("geocoding-api.open-meteo.com", &format!("/v1/search?count=1&format=json&language={}&name={}", if crate::lang::arabic() { "ar" } else { "en" }, sys::url_encode(name)))?;
    let p = v["results"].get(0)?;
    let (lat, lon) = (p["latitude"].as_f64()?, p["longitude"].as_f64()?);
    let country = p["country_code"].as_str().unwrap_or("");
    Some((p["name"].as_str()?.to_owned(), format!("{lat:.2},{lon:.2},{country}")))
}

/// Countries where people think in Fahrenheit.
const FAHRENHEIT: [&str; 13] = ["US", "PR", "GU", "VI", "AS", "MP", "BS", "BZ", "KY", "PW", "FM", "MH", "LR"];

pub fn weather(place: &str, at: &str) -> Option<Weather> {
    let mut p = at.split(',').map(str::trim);
    let (lat, lon): (f64, f64) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    // Many PCs outside the United States keep its region format, so the place has a say too.
    let local = FAHRENHEIT.contains(&p.next().unwrap_or(""));
    let unit = if local && sys::fahrenheit() { "fahrenheit" } else { "celsius" };
    let v = json(
        "api.open-meteo.com",
        &format!(
            "/v1/forecast?latitude={lat}&longitude={lon}&current=temperature_2m,weather_code,is_day\
             &daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=4&temperature_unit={unit}"
        ),
    )?;
    read_weather(place, &v)
}

fn read_weather(place: &str, v: &Value) -> Option<Weather> {
    let now = &v["current"];
    let d = &v["daily"];
    let days = (1..4)
        .filter_map(|i| {
            Some(Day {
                date: d["time"].get(i)?.as_str()?.to_owned(),
                sky: Sky::from_code(d["weather_code"].get(i)?.as_u64()?),
                high: d["temperature_2m_max"].get(i)?.as_f64()?.round() as i32,
                low: d["temperature_2m_min"].get(i)?.as_f64()?.round() as i32,
            })
        })
        .collect();
    Some(Weather {
        place: place.to_owned(),
        temp: now["temperature_2m"].as_f64()?.round() as i32,
        sky: Sky::from_code(now["weather_code"].as_u64()?),
        day: now["is_day"].as_u64() != Some(0),
        days,
    })
}

// ---- synced lyrics, from LRCLIB ------------------------------------------------

/// Lines with the second they start at. Empty when there are none.
pub fn lyrics(title: &str, artist: &str, secs: f64) -> Vec<(f64, String)> {
    let q = format!("track_name={}&artist_name={}", sys::url_encode(title), sys::url_encode(artist));
    let exact = json("lrclib.net", &format!("/api/get?{q}&duration={}", secs.round() as u64));
    let lines = |v: &Value| v["syncedLyrics"].as_str().map(read_lrc).filter(|l| !l.is_empty());
    if let Some(l) = exact.as_ref().and_then(lines) {
        return l;
    }
    // Other recordings run at another pace, so only take one of the same length.
    let any = json("lrclib.net", &format!("/api/search?{q}"));
    any.as_ref()
        .and_then(|v| v.as_array())
        .and_then(|a| a.iter().filter(|v| (v["duration"].as_f64().unwrap_or(0.0) - secs).abs() < 3.0).find_map(lines))
        .unwrap_or_default()
}

/// Reads "[01:02.34] words" lines. One line can carry several times.
fn read_lrc(s: &str) -> Vec<(f64, String)> {
    let mut out: Vec<(f64, String)> = vec![];
    for l in s.lines().take(2000) {
        let (mut rest, mut times) = (l.trim(), vec![]);
        while let Some((t, r)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let Some(at) = t.split_once(':').and_then(|(m, s)| Some(m.parse::<u32>().ok()? as f64 * 60.0 + s.parse::<f64>().ok()?))
            else {
                break;
            };
            times.push(at);
            rest = r.trim_start();
        }
        let text: String = rest.trim().chars().take(200).collect();
        out.extend(times.into_iter().filter(|t| t.is_finite()).map(|t| (t, text.clone())));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

// ---- updates ---------------------------------------------------------------------

pub const RELEASES: &str = "https://github.com/AlizAlharbi/winland/releases/latest";

/// Asks GitHub for the newest version. Only runs when the user presses the button.
pub fn update() -> Update {
    let v = match sys::https("GET", "api.github.com", "/repos/AlizAlharbi/winland/releases/latest", None) {
        Some((200, b)) => serde_json::from_slice::<Value>(&b).ok(),
        // Nothing published, so nothing newer.
        Some((404, _)) => return Update::Latest,
        _ => None,
    };
    match v.as_ref().and_then(|v| v["tag_name"].as_str()) {
        Some(t) if newer(t, env!("CARGO_PKG_VERSION")) => Update::New(t.trim_start_matches('v').chars().take(20).collect()),
        Some(_) => Update::Latest,
        None => Update::Failed,
    }
}

fn newer(tag: &str, mine: &str) -> bool {
    let n = |s: &str| -> Vec<u32> { s.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect() };
    n(tag) > n(mine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("v0.2.0", "0.1.9") && newer("v0.10.0", "0.9.0") && newer("v1.0.0", "0.9.9"));
        assert!(!newer("v0.1.0", "0.1.0") && !newer("v0.1.0", "0.2.0") && !newer("junk", "0.1.0"));
    }

    #[test]
    fn lrc_lines() {
        let l = read_lrc("[ar:Someone]\n[00:12.50] First\n[00:05.00][01:00.00] Twice\nno time\n[00:20.00]\n[xx:1] bad");
        assert_eq!(
            l,
            [(5.0, "Twice".into()), (12.5, "First".into()), (20.0, String::new()), (60.0, "Twice".into())]
        );
    }

    #[test]
    fn weather_reply() {
        let v: Value = serde_json::from_str(
            r#"{"current":{"temperature_2m":23.6,"weather_code":61,"is_day":0},
                "daily":{"time":["2026-01-01","2026-01-02","2026-01-03","2026-01-04"],"weather_code":[0,3,95,71],
                "temperature_2m_max":[25.1,26.4,20.0,-0.4],"temperature_2m_min":[12.0,13.5,9.9,-5.6]}}"#,
        )
        .unwrap();
        let w = read_weather("Oslo", &v).unwrap();
        assert_eq!((w.temp, w.sky, w.day, w.days.len()), (24, Sky::Rain, false, 3));
        assert_eq!((w.days[1].sky, w.days[2].high, w.days[2].low), (Sky::Storm, 0, -6));
        assert!(read_weather("Oslo", &serde_json::json!({"error": true})).is_none());
    }
}
