//! Will the northern lights show here, hour by hour? NOAA's three-day Kp
//! forecast, this place's geomagnetic latitude, the dark and Yr's clouds,
//! drawn as one coloured band per night. A rough guide, no more.

use crate::date_util::{date_to_ts, ts_to_parts};
use crate::weather::HourPoint;
use crust::style;
use std::fs;
use std::path::PathBuf;

const URL: &str = "https://services.swpc.noaa.gov/products/noaa-planetary-k-index-forecast.json";
/// NOAA updates the forecast every few hours; a cached one lasts three.
const TTL: u64 = 3 * 3600;
/// The north geomagnetic pole of the IGRF-14 dipole, 2025.
const POLE: (f64, f64) = (80.8, -72.6);
/// The sun below this many degrees leaves the sky dark enough.
const DARK: f64 = -8.0;

/// One three-hour step of the Kp index: when it starts, in seconds since
/// 1970 (UTC), and its value from 0 (quiet) to 9 (a great storm).
#[derive(Debug, Clone, PartialEq)]
pub struct Kp {
    pub at: i64,
    pub kp: f64,
}

/// The latitude counted from the earth's magnetic pole, which decides
/// where the aurora is. Tromsø has 67°, Oslo 60°.
pub fn mag_lat(lat: f64, lon: f64) -> f64 {
    let r = f64::to_radians;
    let s = r(lat).sin() * r(POLE.0).sin() + r(lat).cos() * r(POLE.0).cos() * r(lon - POLE.1).cos();
    s.asin().to_degrees()
}

/// The southern edge of the aurora at a Kp, in geomagnetic latitude: 66.5°
/// at Kp 0, and about 2° further south for each step up.
fn edge(kp: f64) -> f64 {
    66.5 - 2.05 * kp
}

/// The chance, 0 to 1, that the aurora shows at a geomagnetic latitude:
/// none 2° south of the edge, sure 2° north of it.
pub fn chance(mlat: f64, kp: f64) -> f64 {
    ((mlat - edge(kp) + 2.0) / 4.0).clamp(0.0, 1.0)
}

/// The Kp the aurora needs to reach a geomagnetic latitude.
pub fn needs(mlat: f64) -> f64 {
    ((66.5 - mlat) / 2.05).clamp(0.0, 9.0)
}

/// NOAA's list: [{"time_tag":"2026-12-04T00:00:00","kp":2.33,...}, ...], in UTC.
pub fn parse(json: &str) -> Vec<Kp> {
    let Ok(serde_json::Value::Array(rows)) = serde_json::from_str(json) else { return Vec::new() };
    rows.iter()
        .filter_map(|r| {
            let t = r["time_tag"].as_str()?;
            let n = |a: usize, b: usize| t.get(a..b)?.parse::<u32>().ok();
            let at = date_to_ts(n(0, 4)? as i32, n(5, 7)?, n(8, 10)?, n(11, 13)?, 0, 0);
            Some(Kp { at, kp: r["kp"].as_f64()? })
        })
        .collect()
}

fn cache() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())).join(".astro/kp.json")
}

/// The forecast: from the cache when it is under three hours old (unless
/// forced), else one request to NOAA, else the old cache.
pub fn fetch_cached(force: bool) -> Vec<Kp> {
    let path = cache();
    let cached = fs::read_to_string(&path).map(|s| parse(&s)).unwrap_or_default();
    let age = fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if !force && !cached.is_empty() && age.is_some_and(|a| a.as_secs() < TTL) {
        return cached;
    }
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout_read(std::time::Duration::from_secs(10))
        .build();
    let body = agent.get(URL).set("User-Agent", "astro (github.com/isene/astro)").call().ok().and_then(|r| r.into_string().ok());
    let fresh = body.as_deref().map(parse).unwrap_or_default();
    if fresh.is_empty() {
        return cached;
    }
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(&path, body.unwrap_or_default());
    fresh
}

fn kp_at(kp: &[Kp], utc: i64) -> Option<f64> {
    kp.iter().find(|k| k.at <= utc && utc < k.at + 3 * 3600).map(|k| k.kp)
}

/// One hour of a night, as the band shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hour {
    /// Gone, or beyond the forecast.
    Blank,
    /// The sun is up or too close below the horizon.
    Light,
    /// Dark, with the chance of seeing it: aurora times clear sky. `clear`
    /// is false when the clouds are over the cloud limit astro colours by.
    Dark { aurora: f64, cloud: Option<i64>, kp: f64, clear: bool },
}

impl Hour {
    fn aurora(&self) -> f64 {
        if let Hour::Dark { aurora, .. } = *self { aurora } else { 0.0 }
    }

    fn seen(&self) -> f64 {
        match *self {
            Hour::Dark { aurora, cloud, clear: true, .. } => aurora * (1.0 - cloud.unwrap_or(0) as f64 / 100.0),
            _ => 0.0,
        }
    }

    fn cell(&self, w: usize) -> String {
        let blank = " ".repeat(w);
        match *self {
            Hour::Blank => blank,
            Hour::Light => style::bg(&blank, 60),
            Hour::Dark { aurora, clear: false, .. } if aurora >= 0.5 => style::bg(&blank, 242),
            Hour::Dark { .. } => {
                let s = self.seen();
                let green = [234, 22, 28, 34, 40, 46, 83];
                let i = if s < 0.15 { 0 } else { 1 + ((s - 0.15) / 0.85 * 5.99) as usize };
                style::bg(&blank, green[i.min(6)])
            }
        }
    }
}

/// What the picture under the bands shows: tonight's best hour, as how
/// bright the aurora is and the cloud cover, each from 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Scene {
    pub aurora: f64,
    pub cloud: f64,
}

/// The aurora view: a heading, one band per night from noon to noon, and
/// a key, with tonight's scene for the picture. `hours` is astro's Yr
/// forecast in local time; `now` is UTC. An hour with more cloud than
/// `cloud_limit` (%) is cloudy, as in astro's weather list.
#[allow(clippy::too_many_arguments)]
pub fn view(place: &str, lat: f64, lon: f64, tz: f64, hours: &[HourPoint], kp: &[Kp], now: i64, width: u16, cloud_limit: i64) -> (String, Scene) {
    let mlat = mag_lat(lat, lon);
    let off = (tz * 3600.0) as i64;
    // Three columns an hour when the row (label, 24 hours, best text) fits.
    let w = if width >= 120 { 3 } else { 2 };
    // Yr's clouds by local hour; after two days it gives one every six hours.
    let clouds: std::collections::HashMap<i64, i64> = hours
        .iter()
        .filter_map(|h| {
            let n = |a: usize, b: usize| h.date.get(a..b)?.parse::<u32>().ok();
            Some((date_to_ts(n(0, 4)? as i32, n(5, 7)?, n(8, 10)?, h.hour as u32, 0, 0), h.cloud))
        })
        .collect();
    let cloud_at = |local: i64| (0..6).find_map(|b| clouds.get(&(local - b * 3600)).copied());

    let reach = match needs(mlat).ceil() {
        k if k < 1.0 => "the aurora reaches here even on quiet nights".to_string(),
        k => format!("the aurora reaches here from about Kp {k:.0}"),
    };
    let mut out = format!("{}\n\nGeomagnetic latitude {mlat:.1}°: {reach}.\n", style::bold(&format!("Aurora at {place}")));
    if let Some(k) = kp_at(kp, now) {
        let top = kp.iter().filter(|k| k.at + 3 * 3600 > now).max_by(|a, b| a.kp.total_cmp(&b.kp));
        let when = top.map(|t| {
            let (_, m, d, h, _, _) = ts_to_parts(t.at + off);
            format!(", {} {d}.{m} at {h:02}:00", weekday(t.at + off))
        });
        out += &format!("Kp now {k:.1}; the highest ahead is {:.1}{}.\n", top.map_or(k, |t| t.kp), when.unwrap_or_default());
    } else {
        out += "No Kp forecast: NOAA could not be reached.\n";
    }

    // Hour marks over the bands: 12, 15, 18, ... 09.
    let mut marks = " ".repeat(11);
    for i in 0..24 {
        let h = (12 + i) % 24;
        marks += &if i % 3 == 0 { format!("{:<w$}", format!("{h:02}")) } else { " ".repeat(w) };
    }
    out += &format!("\n{}\n", style::fg(&marks, 244));

    // The night under way: from noon today, or from yesterday's before noon.
    let first = (now + off - 12 * 3600).div_euclid(86400) * 86400 + 12 * 3600;
    let mut shown = 0;
    let mut scene = Scene::default();
    let mut painted = String::new();
    for night in 0..4 {
        let noon = first + night * 86400;
        let band: Vec<Hour> = (0..24)
            .map(|i| {
                let local = noon + i * 3600;
                let utc = local - off;
                let Some(k) = kp_at(kp, utc).filter(|_| utc + 3600 > now) else { return Hour::Blank };
                let (y, m, d, h, _, _) = ts_to_parts(local);
                let (lst, bodies) = orbit::sky_at(y, m, d, h as f64 + 0.5, lat, lon, tz);
                let sun = bodies.iter().find(|b| b.0 == "sun").map_or(-90.0, |b| starmap::altaz(b.1, b.2, lst, lat).0);
                if sun > DARK {
                    return Hour::Light;
                }
                let cloud = cloud_at(local);
                Hour::Dark { aurora: chance(mlat, k), cloud, kp: k, clear: cloud.unwrap_or(0) <= cloud_limit }
            })
            .collect();
        if shown == 3 || !band.iter().any(|h| matches!(h, Hour::Dark { .. })) {
            continue;
        }
        shown += 1;
        if shown == 1 {
            // The clearest hour, or the strongest aurora when clouds hide all.
            // The aurora is as bright as the Kp (8 is a big storm) times the
            // chance that it shows here at all; the first of equal hours.
            let top = band.iter().enumerate().rev().max_by(|a, b| (a.1.seen(), a.1.aurora()).partial_cmp(&(b.1.seen(), b.1.aurora())).unwrap_or(std::cmp::Ordering::Equal));
            if let Some((i, Hour::Dark { aurora, cloud, kp, .. })) = top {
                let cloud = cloud.unwrap_or(0);
                scene = Scene { aurora: aurora * (kp / 8.0).clamp(0.1, 1.0), cloud: cloud as f64 / 100.0 };
                painted = format!("\nThe picture: tonight at {:02}:00, Kp {kp:.1}, {cloud}% cloud.", (12 + i) % 24);
            }
        }
        // A night runs from noon to noon, so it is named by both days.
        let cells: String = band.iter().map(|h| h.cell(w)).collect();
        out += &format!("{}–{}    {cells}  {}\n", weekday(noon), weekday(noon + 86400), best(&band, mlat));
    }

    out += &format!(
        "\n{} aurora and clear sky, brighter is better   {} aurora, but cloudy\n{} too weak here   {} sky too light\n",
        style::bg("   ", 46),
        style::bg("   ", 242),
        style::bg("   ", 234),
        style::bg("   ", 60)
    );
    out += &style::fg("\nKp: NOAA's three-day forecast. Clouds: Yr. The aurora's edge moves about 2° south per Kp step.", 244);
    out += &painted;
    (out, scene)
}

/// Tonight as a picture: mountains and a cabin by still water under the
/// stars, aurora curtains as strong as the forecast, clouds as thick.
/// `cell` is None on the terminal and a cell size in pixels in tests.
pub fn art(scene: Scene, cols: u16, rows: u16, cell: Option<(u16, u16)>) -> glow::Canvas {
    use std::f64::consts::{PI, TAU};
    let mut c = glow::Canvas::sized(cols, rows, cell);
    let (w, h) = (c.w, c.h);
    let (wf, hf) = (w as f64, h as f64);
    let horizon = (hf * 0.70) as usize;
    let hz = horizon as f64;
    // The sky as light added up, red, green and blue, row by row.
    let mut sky = vec![[0.0f64; 3]; w * horizon];
    for y in 0..horizon {
        let t = y as f64 / hz;
        let glow = 40.0 * (0.12 + 0.88 * scene.aurora) * (-(hz - y as f64) / (0.08 * hf)).exp();
        let base = [4.0 + 10.0 * t, 6.0 + 16.0 * t + glow, 20.0 + 26.0 * t + glow * 0.5];
        sky[y * w..(y + 1) * w].fill(base);
    }
    // Stars, in the same places every time.
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    for _ in 0..w * horizon / 600 {
        let (x, y, b) = ((rnd() * wf) as usize, (rnd() * hz) as usize, 50.0 + 205.0 * rnd().powi(3));
        let p = &mut sky[(y * w + x).min(w * horizon - 1)];
        *p = [p[0] + b, p[1] + b, p[2] + b * 1.1];
    }
    // Two curtains: a sharp green lower edge, fading up into violet-red.
    let strength = 0.12 + 0.88 * scene.aurora;
    let tall = hf * (0.20 + 0.30 * scene.aurora);
    for j in 0..2 {
        let jf = j as f64;
        for x in 0..w {
            let (u, xf) = (x as f64 / wf, x as f64);
            let edge = hz - hf * (0.12 + 0.13 * jf) - hf * 0.08 * (TAU * (0.7 * u + 0.3 * jf)).sin() - hf * 0.03 * (TAU * 2.3 * u + jf).sin();
            let rays = (0.55 + 0.25 * (xf * 0.071 + jf).sin() + 0.15 * (xf * 0.193 + 2.0 * jf).sin() + 0.05 * (xf * 0.43).sin()).clamp(0.0, 1.0);
            let amp = strength * rays * (PI * u).sin().powf(0.7) * if j == 0 { 1.0 } else { 0.6 };
            for y in 0..horizon {
                let d = (edge - y as f64) / tall;
                let k = if d >= 0.0 { (-2.6 * d).exp() } else { (d * tall / (0.012 * hf)).exp() };
                if k < 0.01 {
                    continue;
                }
                let (g, m) = (k * amp, d.clamp(0.0, 1.0));
                let p = &mut sky[y * w + x];
                *p = [p[0] + (60.0 + 140.0 * m) * g, p[1] + (255.0 - 200.0 * m) * g, p[2] + (130.0 - 10.0 * m) * g];
            }
        }
    }
    // Clouds: more cover, more of the sky under them.
    if scene.cloud > 0.05 {
        let level = 2.2 - 4.4 * scene.cloud;
        for y in 0..horizon {
            for x in 0..w {
                let (xf, yf) = (x as f64, y as f64);
                let n = (xf * 0.006 + yf * 0.002).sin() + 0.6 * (xf * 0.017 - yf * 0.011 + 1.3).sin()
                    + 0.4 * (xf * 0.041 + yf * 0.029 + 2.1).sin() + 0.5 * (yf * 0.02).sin();
                let a = ((n - level) / 0.6).clamp(0.0, 1.0);
                if a > 0.0 {
                    // Grey, lighter where the cloud is thick, with a fifth of
                    // the light behind it showing through.
                    let g = 34.0 + 22.0 * ((n - level) / 2.0).clamp(0.0, 1.0);
                    let p = &mut sky[y * w + x];
                    *p = [p[0] * (1.0 - 0.8 * a) + g * a, p[1] * (1.0 - 0.8 * a) + (g + 3.0) * a, p[2] * (1.0 - 0.8 * a) + (g + 12.0) * a];
                }
            }
        }
    }
    // Mountains, and a cabin with a lit window on the shore.
    for x in 0..w {
        let u = x as f64 / wf;
        let ridge = hz - hf * (0.07 + 0.05 * (TAU * 1.3 * u + 0.4).sin().max(-0.3) + 0.035 * (TAU * 3.7 * u + 1.0).sin() + 0.015 * (TAU * 9.1 * u).sin());
        for y in (ridge.max(0.0) as usize)..horizon {
            sky[y * w + x] = [10.0, 12.0, 22.0];
        }
    }
    let (cx, cw, ch) = ((wf * 0.16) as usize, (wf * 0.035).max(6.0) as usize, (hf * 0.05).max(4.0) as usize);
    for dy in 0..ch * 2 {
        let y = horizon - 1 - dy.min(horizon - 1);
        // Walls for the lower half, a roof that narrows above them.
        let inset = if dy < ch { 0 } else { (dy - ch) * cw / (ch * 2) };
        for x in (cx + inset).min(w)..(cx + cw - inset).min(w) {
            sky[y * w + x] = [3.0, 3.0, 6.0];
        }
    }
    let win = (cw / 4).max(2);
    for dy in ch / 3..ch / 3 + win {
        for x in (cx + cw / 2 - win / 2).min(w)..(cx + cw / 2 + win / 2).min(w) {
            sky[(horizon - 1 - dy.min(horizon - 1)) * w + x] = [255.0, 190.0, 90.0];
        }
    }
    // The sky into the canvas, then the water: the sky upside down, darker
    // and rippled.
    let px = |p: [f64; 3]| (p[0].min(255.0) as u8, p[1].min(255.0) as u8, p[2].min(255.0) as u8);
    for y in 0..horizon {
        for x in 0..w {
            c.put(x, y, px(sky[y * w + x]));
        }
    }
    for y in horizon..h {
        let dy = (y - horizon) as f64;
        let from = horizon.saturating_sub(1 + y - horizon);
        let shift = ((1.5 + 0.03 * dy) * (dy * 0.7).sin()) as i64;
        for x in 0..w {
            let sx = (x as i64 + shift).clamp(0, w as i64 - 1) as usize;
            let p = sky[from * w + sx];
            c.put(x, y, px([p[0] * 0.55 + 2.0, p[1] * 0.55 + 4.0, p[2] * 0.55 + 10.0]));
        }
    }
    c
}

/// The day of the week of a local time in seconds; 1 Jan 1970 was a Thursday.
fn weekday(local: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][local.div_euclid(86400).rem_euclid(7) as usize]
}

/// The night's best stretch of hours, or why it has none.
fn best(band: &[Hour], mlat: f64) -> String {
    let good: Vec<bool> = band.iter().map(|h| h.seen() >= 0.5).collect();
    let mut run = (0, 0);
    let mut i = 0;
    while i < good.len() {
        let start = i;
        while i < good.len() && good[i] {
            i += 1;
        }
        if i - start > run.1 - run.0 {
            run = (start, i);
        }
        i += 1;
    }
    if run.1 > run.0 {
        let part = &band[run.0..run.1];
        let top = part.iter().map(|h| if let Hour::Dark { kp, .. } = h { *kp } else { 0.0 }).fold(0.0, f64::max);
        let clouds: Vec<i64> = part.iter().filter_map(|h| if let Hour::Dark { cloud, .. } = h { *cloud } else { None }).collect();
        let cloud = if clouds.is_empty() { String::new() } else { format!(", {}% cloud", clouds.iter().sum::<i64>() / clouds.len() as i64) };
        let text = format!("best {:02}–{:02}, Kp {top:.1}{cloud}", (12 + run.0) % 24, (12 + run.1) % 24);
        return style::fg(&text, 83);
    }
    let dark: Vec<&Hour> = band.iter().filter(|h| matches!(h, Hour::Dark { .. })).collect();
    let text = if dark.is_empty() {
        String::new()
    } else if dark.iter().all(|h| matches!(h, Hour::Dark { aurora, .. } if *aurora < 0.5)) {
        format!("too weak: needs Kp {:.0}", needs(mlat).ceil())
    } else {
        "cloudy".to_string()
    };
    style::fg(&text, 244)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tromso_sits_under_the_aurora_and_oslo_needs_a_storm() {
        let tromso = mag_lat(69.65, 18.96);
        let oslo = mag_lat(59.91, 10.75);
        assert!((66.5..68.5).contains(&tromso), "{tromso}");
        assert!((59.0..61.0).contains(&oslo), "{oslo}");
        assert!(chance(tromso, 1.0) > 0.9);
        assert!(chance(oslo, 1.0) < 0.1);
        assert!(chance(oslo, 5.0) > 0.9);
        assert_eq!(needs(oslo).ceil(), 4.0);
    }

    #[test]
    fn noaa_forecast_is_read_in_utc() {
        let k = parse(r#"[{"time_tag":"2026-12-04T21:00:00","kp":4.67,"observed":"predicted","noaa_scale":"G1"}]"#);
        assert_eq!(k, vec![Kp { at: date_to_ts(2026, 12, 4, 21, 0, 0), kp: 4.67 }]);
        assert_eq!(kp_at(&k, k[0].at + 3600), Some(4.67));
        assert_eq!(kp_at(&k, k[0].at + 3 * 3600), None);
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn the_best_hours_are_the_longest_clear_dark_stretch() {
        let d = |aurora: f64, cloud: i64| Hour::Dark { aurora, cloud: Some(cloud), kp: 3.0, clear: cloud <= 40 };
        let mut band = vec![Hour::Light; 24];
        band[8..12].copy_from_slice(&[d(1.0, 10), d(1.0, 10), d(1.0, 90), d(1.0, 10)]);
        assert!(best(&band, 67.0).contains("best 20–22, Kp 3.0, 10% cloud"));
        band[8..12].copy_from_slice(&[d(1.0, 95); 4]);
        assert!(best(&band, 67.0).contains("cloudy"));
        // Half cloud is over astro's 40% limit: cloudy, as the weather list says.
        band[8..12].copy_from_slice(&[d(1.0, 45); 4]);
        assert!(best(&band, 67.0).contains("cloudy"));
        band[8..12].copy_from_slice(&[d(0.1, 0); 4]);
        assert!(best(&band, 60.0).contains("too weak: needs Kp 4"));
    }

    #[test]
    fn a_quiet_night_paints_a_faint_aurora_and_names_its_hour() {
        // Kautokeino on 4 December 2026: Kp 1.3, clear from 20 under 30% cloud.
        let now = date_to_ts(2026, 12, 4, 11, 0, 0);
        let kp: Vec<Kp> = (0..8).map(|i| Kp { at: now - 3600 + i * 3 * 3600, kp: 1.3 }).collect();
        let hours: Vec<HourPoint> = (0..24)
            .map(|i| {
                let (y, m, d, h, _, _) = ts_to_parts(now + 3600 + i * 3600);
                HourPoint { date: format!("{y:04}-{m:02}-{d:02}"), hour: h as i64, cloud: if (8..13).contains(&i) { 30 } else { 100 }, ..Default::default() }
            })
            .collect();
        let (text, scene) = view("Kautokeino", 69.01, 23.04, 1.0, &hours, &kp, now, 160, 40);
        assert!(scene.aurora < 0.3, "{scene:?}");
        assert_eq!(scene.cloud, 0.3);
        assert!(text.contains("The picture: tonight at 20:00, Kp 1.3, 30% cloud."), "{text}");
        assert!(text.contains("Fri–Sat"), "{text}");
    }

    #[test]
    fn a_strong_night_paints_green_curtains_and_clouds_cover_them() {
        let green = |s: Scene| {
            let c = art(s, 40, 10, Some((10, 20)));
            // Aurora light is green over red; grey cloud and stars are not.
            c.rgba.chunks(4).map(|p| p[1].saturating_sub(p[0]) as u64).sum::<u64>()
        };
        let (quiet, storm) = (green(Scene { aurora: 0.0, cloud: 0.0 }), green(Scene { aurora: 1.0, cloud: 0.0 }));
        assert!(storm > quiet * 2, "{storm} vs {quiet}");
        assert!(green(Scene { aurora: 1.0, cloud: 1.0 }) < storm);
    }
}
