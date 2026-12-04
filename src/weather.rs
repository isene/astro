// Weather fetching from met.no. Adapted from tock's weather.rs with a
// file-based cache and hourly detail retention.

use serde_json::Value as JsonValue;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Default)]
pub struct HourPoint {
    pub time: String,
    pub date: String,
    pub hour: i64,
    pub hour_str: String,       // "HH" zero-padded
    pub temp: f64,
    pub wind: f64,
    pub gust: f64,
    pub wind_dir: i64,
    pub wind_dir_name: String,
    pub cloud: i64,
    pub cloud_low: i64,
    pub cloud_high: i64,
    pub fog: f64,
    pub humidity: f64,
    pub dew_point: f64,
    pub pressure: f64,
    pub uv: f64,
    pub precip: f64,
    pub symbol: String,         // met.no symbol code like "partlycloudy_day"
}

pub fn wind_dir_name(deg: i64) -> &'static str {
    let idx = ((deg.rem_euclid(360)) / 45) as usize;
    match idx {
        0 => "N", 1 => "NE", 2 => "E", 3 => "SE",
        4 => "S", 5 => "SW", 6 => "W", 7 => "NW",
        _ => "N",
    }
}

#[derive(Debug, Clone)]
pub struct DayForecast {
    pub date: String,
    pub temp_high: f64,
    pub temp_low: f64,
    pub temp_mid: f64,
    pub wind: f64,
    pub cloud: i64,
    pub humidity: f64,
    pub symbol: String,
    pub hours: Vec<HourPoint>,
}

fn cache_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".astro/weather_cache.json")
}

const CACHE_TTL_SECS: u64 = 3 * 3600;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// The forecast for a place: from the cache when it is under three hours
/// old, else one request to Yr, else the last forecast cached for it (off
/// line, or in a browser, where the site puts a fresh cache each day).
pub fn fetch_cached(lat: f64, lon: f64, force: bool) -> Vec<DayForecast> {
    let list = entries();
    let cached = pick(&list, lat, lon);
    if let (false, Some((fetched, days))) = (force, &cached) {
        if now_secs().saturating_sub(*fetched) < CACHE_TTL_SECS {
            return days.clone();
        }
    }
    let fresh = fetch_weather(lat, lon);
    if fresh.is_empty() {
        return cached.map(|c| c.1).unwrap_or_default();
    }
    let entry = serde_json::json!({
        "fetched_at": now_secs(),
        "lat": lat,
        "lon": lon,
        "days": fresh.iter().map(serialize_day).collect::<Vec<_>>(),
    });
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, serde_json::json!({ "places": merged(list, entry) }).to_string());
    fresh
}

/// The cached places, newest first. The cache before 0.1.50 held one.
fn entries() -> Vec<JsonValue> {
    let Some(v) = std::fs::read_to_string(cache_path()).ok().and_then(|r| serde_json::from_str::<JsonValue>(&r).ok()) else {
        return Vec::new();
    };
    match v.get("places").and_then(|p| p.as_array()) {
        Some(list) => list.clone(),
        None if v.get("lat").is_some() => vec![v],
        None => Vec::new(),
    }
}

fn near(e: &JsonValue, lat: f64, lon: f64) -> bool {
    let at = |k| e.get(k).and_then(JsonValue::as_f64);
    matches!((at("lat"), at("lon")), (Some(a), Some(o)) if (a - lat).abs() <= 0.01 && (o - lon).abs() <= 0.01)
}

/// A place's cached forecast and when it was fetched.
fn pick(list: &[JsonValue], lat: f64, lon: f64) -> Option<(u64, Vec<DayForecast>)> {
    let e = list.iter().find(|e| near(e, lat, lon))?;
    let days = e.get("days")?.as_array()?.iter().map(parse_day).collect::<Option<Vec<_>>>()?;
    Some((e.get("fetched_at")?.as_u64()?, days))
}

/// The list with a place's new forecast first, the old one gone, and room
/// for twenty places, so going back to a saved place needs no request.
fn merged(list: Vec<JsonValue>, entry: JsonValue) -> Vec<JsonValue> {
    let (lat, lon) = (entry["lat"].as_f64().unwrap_or(0.0), entry["lon"].as_f64().unwrap_or(0.0));
    let mut out = vec![entry];
    out.extend(list.into_iter().filter(|e| !near(e, lat, lon)));
    out.truncate(20);
    out
}

fn serialize_day(d: &DayForecast) -> JsonValue {
    serde_json::json!({
        "date": d.date,
        "temp_high": d.temp_high,
        "temp_low": d.temp_low,
        "temp_mid": d.temp_mid,
        "wind": d.wind,
        "cloud": d.cloud,
        "humidity": d.humidity,
        "symbol": d.symbol,
        "hours": d.hours.iter().map(|h| serde_json::json!({
            "time": h.time, "date": h.date, "hour": h.hour, "hour_str": h.hour_str,
            "temp": h.temp, "wind": h.wind, "gust": h.gust,
            "wind_dir": h.wind_dir, "wind_dir_name": h.wind_dir_name,
            "cloud": h.cloud, "cloud_low": h.cloud_low, "cloud_high": h.cloud_high,
            "fog": h.fog, "humidity": h.humidity,
            "dew_point": h.dew_point, "pressure": h.pressure,
            "uv": h.uv, "precip": h.precip, "symbol": h.symbol,
        })).collect::<Vec<_>>(),
    })
}

fn parse_day(v: &JsonValue) -> Option<DayForecast> {
    let obj = v.as_object()?;
    let hours_arr = obj.get("hours")?.as_array()?;
    let mut hours = Vec::with_capacity(hours_arr.len());
    for h in hours_arr {
        let ho = h.as_object()?;
        let hour: i64 = ho.get("hour")?.as_i64()?;
        hours.push(HourPoint {
            time: ho.get("time")?.as_str()?.to_string(),
            date: ho.get("date")?.as_str()?.to_string(),
            hour,
            hour_str: ho.get("hour_str").and_then(|v| v.as_str()).map(|s| s.to_string())
                .unwrap_or_else(|| format!("{:02}", hour)),
            temp: ho.get("temp")?.as_f64()?,
            wind: ho.get("wind")?.as_f64()?,
            gust: ho.get("gust")?.as_f64()?,
            wind_dir: ho.get("wind_dir").and_then(|v| v.as_i64()).unwrap_or(0),
            wind_dir_name: ho.get("wind_dir_name").and_then(|v| v.as_str()).unwrap_or("N").to_string(),
            cloud: ho.get("cloud")?.as_i64()?,
            cloud_low: ho.get("cloud_low").and_then(|v| v.as_i64()).unwrap_or(0),
            cloud_high: ho.get("cloud_high").and_then(|v| v.as_i64()).unwrap_or(0),
            fog: ho.get("fog")?.as_f64()?,
            humidity: ho.get("humidity")?.as_f64()?,
            dew_point: ho.get("dew_point")?.as_f64()?,
            pressure: ho.get("pressure")?.as_f64()?,
            uv: ho.get("uv")?.as_f64()?,
            precip: ho.get("precip")?.as_f64()?,
            symbol: ho.get("symbol")?.as_str()?.to_string(),
        });
    }
    Some(DayForecast {
        date: obj.get("date")?.as_str()?.to_string(),
        temp_high: obj.get("temp_high")?.as_f64()?,
        temp_low: obj.get("temp_low")?.as_f64()?,
        temp_mid: obj.get("temp_mid")?.as_f64()?,
        wind: obj.get("wind")?.as_f64()?,
        cloud: obj.get("cloud")?.as_i64()?,
        humidity: obj.get("humidity")?.as_f64()?,
        symbol: obj.get("symbol")?.as_str()?.to_string(),
        hours,
    })
}

pub fn fetch_weather(lat: f64, lon: f64) -> Vec<DayForecast> {
    let url = format!(
        "https://api.met.no/weatherapi/locationforecast/2.0/complete?lat={}&lon={}",
        lat, lon
    );

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout_read(std::time::Duration::from_secs(10))
        .build();

    let resp = match agent
        .get(&url)
        .set("User-Agent", "nova-astronomy/0.1 g@isene.com")
        .set("Accept-Encoding", "identity")
        .call()
    {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };

    let body: JsonValue = match resp.into_json() {
        Ok(v) => v,
        Err(_) => return Vec::new(),
    };

    let timeseries = match body.pointer("/properties/timeseries") {
        Some(JsonValue::Array(arr)) => arr,
        _ => return Vec::new(),
    };

    let mut by_date: std::collections::BTreeMap<String, Vec<HourPoint>> = std::collections::BTreeMap::new();

    for ts in timeseries {
        let time = match ts.get("time").and_then(|v| v.as_str()) {
            Some(t) => t.to_string(),
            None => continue,
        };
        let details = match ts.pointer("/data/instant/details") {
            Some(d) => d,
            None => continue,
        };
        // Hourly for the first two days or so; after that each point
        // carries the next six hours (and the last ones twelve).
        let next_1h = ts
            .pointer("/data/next_1_hours")
            .or_else(|| ts.pointer("/data/next_6_hours"))
            .or_else(|| ts.pointer("/data/next_12_hours"));

        let date = time[..10].to_string();
        let hour: i64 = time[11..13].parse().unwrap_or(-1);

        let f = |k: &str| details.get(k).and_then(|v| v.as_f64()).unwrap_or(0.0);

        let cloud = f("cloud_area_fraction") as i64;
        let precip = next_1h
            .and_then(|n| n.pointer("/details/precipitation_amount"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let symbol = next_1h
            .and_then(|n| n.pointer("/summary/symbol_code"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "fair".into());

        let wind_dir = f("wind_from_direction") as i64;
        by_date.entry(date.clone()).or_default().push(HourPoint {
            time: time.clone(),
            date: date.clone(),
            hour,
            hour_str: format!("{:02}", hour),
            temp: f("air_temperature"),
            wind: f("wind_speed"),
            gust: f("wind_speed_of_gust"),
            wind_dir,
            wind_dir_name: wind_dir_name(wind_dir).to_string(),
            cloud,
            cloud_low: f("cloud_area_fraction_low") as i64,
            cloud_high: f("cloud_area_fraction_high") as i64,
            fog: f("fog_area_fraction"),
            humidity: f("relative_humidity"),
            dew_point: f("dew_point_temperature"),
            pressure: f("air_pressure_at_sea_level"),
            uv: f("ultraviolet_index_clear_sky"),
            precip,
            symbol,
        });
    }

    let mut days = Vec::new();
    for (date, hours) in by_date {
        if hours.is_empty() { continue; }
        let temps: Vec<f64> = hours.iter().map(|h| h.temp).collect();
        let temp_high = (temps.iter().cloned().fold(f64::NEG_INFINITY, f64::max) * 10.0).round() / 10.0;
        let temp_low = (temps.iter().cloned().fold(f64::INFINITY, f64::min) * 10.0).round() / 10.0;
        let mid_idx = hours.iter().position(|h| h.hour == 12).unwrap_or(hours.len() / 2);
        let midday = &hours[mid_idx];
        let humidity: f64 = hours.iter().map(|h| h.humidity).sum::<f64>() / hours.len() as f64;
        days.push(DayForecast {
            date,
            temp_high,
            temp_low,
            temp_mid: (midday.temp * 10.0).round() / 10.0,
            wind: midday.wind,
            cloud: midday.cloud,
            humidity: (humidity * 10.0).round() / 10.0,
            symbol: symbol_char_from_code(&midday.symbol).to_string(),
            hours,
        });
    }
    days
}

fn symbol_char_from_code(code: &str) -> &'static str {
    let base = code.split('_').next().unwrap_or(code);
    match base {
        "clearsky" | "fair" => "\u{2600}",
        "partlycloudy" => "\u{26C5}",
        "cloudy" => "\u{2601}",
        "fog" => "\u{1F32B}",
        "lightrain" | "lightrainshowers" => "\u{1F326}",
        "rain" | "rainshowers" | "heavyrain" | "heavyrainshowers" => "\u{1F327}",
        "snow" | "snowshowers" | "lightsnow" | "heavysnow" => "\u{1F328}",
        "sleet" | "lightsleet" | "heavysleet" => "\u{1F328}",
        "thunderstorm" | "heavyrainandthunder" => "\u{26C8}",
        _ => "\u{26C5}",
    }
}

/// Astropanel condition points. Higher = worse viewing.
/// 0-1 = green, 2-3 = yellow, 4+ = red.
pub fn condition_points(
    cloud: i64,
    humidity: f64,
    temp: f64,
    wind: f64,
    cloud_limit: i64,
    humidity_limit: f64,
    temp_limit: f64,
    wind_limit: f64,
) -> i32 {
    let mut p = 0;
    if cloud > cloud_limit { p += 2; }
    if (cloud as f64) > (100.0 - cloud_limit as f64) / 2.0 { p += 1; }
    if cloud > 90 { p += 1; }
    if humidity > humidity_limit { p += 1; }
    if temp < temp_limit { p += 1; }
    if temp < temp_limit - 7.0 { p += 1; }
    if wind > wind_limit { p += 1; }
    if wind > 2.0 * wind_limit { p += 1; }
    p as i32
}

pub fn condition_color(points: i32) -> u8 {
    if points >= 4 { 196 } else if points >= 2 { 226 } else { 46 }
}

#[allow(dead_code)]
pub fn hashmap_by_date(days: &[DayForecast]) -> HashMap<String, DayForecast> {
    days.iter().map(|d| (d.date.clone(), d.clone())).collect()
}

/// Yr gives each hour in UTC ("2026-12-03T16:00:00Z"). Set its date and
/// hour to local time, `tz` hours east, as the rest of the app reads them.
pub fn to_local(h: &mut HourPoint, tz: f64) {
    let t = &h.time;
    let num = |a: usize, b: usize| t.get(a..b).and_then(|s| s.parse::<u32>().ok());
    let (Some(y), Some(m), Some(d), Some(hr)) = (num(0, 4), num(5, 7), num(8, 10), num(11, 13)) else { return };
    let ts = crate::date_util::date_to_ts(y as i32, m, d, hr, 0, 0) + (tz * 3600.0) as i64;
    let (y, m, d, hr, _, _) = crate::date_util::ts_to_parts(ts);
    h.date = format!("{y:04}-{m:02}-{d:02}");
    h.hour = hr as i64;
    h.hour_str = format!("{hr:02}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cache_keeps_each_place_and_puts_the_newest_first() {
        let e = |lat: f64, t: u64| serde_json::json!({ "fetched_at": t, "lat": lat, "lon": 10.0, "days": [] });
        let list = merged(vec![e(59.91, 1), e(69.65, 2)], e(59.91, 3));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["fetched_at"], 3);
        assert_eq!(pick(&list, 69.65, 10.0).map(|p| p.0), Some(2));
        assert_eq!(pick(&list, 40.0, 10.0).map(|p| p.0), None);
        let many = (0..30).fold(Vec::new(), |l, i| merged(l, e(i as f64, i)));
        assert_eq!(many.len(), 20);
    }

    #[test]
    fn a_utc_hour_from_yr_becomes_local_time() {
        let mut h = HourPoint {
            time: "2026-12-03T23:00:00Z".into(), date: "2026-12-03".into(), hour: 23, hour_str: "23".into(),
            temp: 0.0, wind: 0.0, gust: 0.0, wind_dir: 0, wind_dir_name: String::new(), cloud: 0, cloud_low: 0,
            cloud_high: 0, fog: 0.0, humidity: 0.0, dew_point: 0.0, pressure: 0.0, uv: 0.0, precip: 0.0,
            symbol: String::new(),
        };
        to_local(&mut h, 1.0);
        assert_eq!((h.date.as_str(), h.hour, h.hour_str.as_str()), ("2026-12-04", 0, "00"));
    }
}
