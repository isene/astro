use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub fn astro_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".astro")
}

pub fn config_path() -> PathBuf { astro_dir().join("config.yml") }

pub fn ensure_dir() {
    let _ = std::fs::create_dir_all(astro_dir());
    // One-shot migration from ~/.nova or ~/.scope on first launch.
    // Leaves the source directories alone (user can clean up manually).
    let cfg = config_path();
    if !cfg.exists() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
        let nova_cfg = PathBuf::from(&home).join(".nova/config.yml");
        if nova_cfg.exists() {
            let _ = std::fs::copy(&nova_cfg, &cfg);
        }
    }
    // Bring scope's catalog over too if it exists and astro's doesn't.
    let scope_db = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/tmp".into()))
        .join(".scope/data.json");
    let astro_gear = astro_dir().join("gear.json");
    if !astro_gear.exists() && scope_db.exists() {
        let _ = std::fs::copy(&scope_db, &astro_gear);
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Config {
    pub location: String,
    #[serde(default = "default_tz_name")]
    pub tz_name: String,
    pub lat: f64,
    pub lon: f64,
    pub tz: f64,
    #[serde(default = "default_cloud")]
    pub cloud_limit: i64,
    #[serde(default = "default_humidity")]
    pub humidity_limit: f64,
    #[serde(default = "default_temp")]
    pub temp_limit: f64,
    #[serde(default = "default_wind")]
    pub wind_limit: f64,
    #[serde(default = "default_bortle")]
    pub bortle: f64,
    #[serde(default = "default_true")]
    pub show_planets: bool,
    #[serde(default = "default_true")]
    pub show_events: bool,
    /// Pictures open as the eyepiece shows them (the `r` toggle).
    #[serde(default)]
    pub eyepiece_view: bool,
    /// Wi-Fi network name → "Place lat lon". Each hour the wallpaper
    /// looks up the network it is on, and a match becomes the location.
    #[serde(default)]
    pub wifi: std::collections::BTreeMap<String, String>,
    /// Saved places, in the order they came. `L` lists them.
    #[serde(default)]
    pub places: Vec<Place>,
}

/// A saved place: its name, where it is and its time zone.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
    #[serde(default = "default_tz_name")]
    pub tz_name: String,
    /// The offset in hours when `astro --refresh` last looked it up, for a
    /// machine with no time zone files (astro in a browser).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tz: Option<f64>,
}

impl Place {
    /// Within about a kilometre: the same place under another name.
    pub fn same(&self, o: &Place) -> bool {
        (self.lat - o.lat).abs() < 0.01 && (self.lon - o.lon).abs() < 0.01
    }
}

fn default_cloud() -> i64 { 40 }
fn default_humidity() -> f64 { 80.0 }
fn default_temp() -> f64 { -10.0 }
fn default_wind() -> f64 { 8.0 }
fn default_bortle() -> f64 { 4.0 }
fn default_tz_name() -> String { "Europe/Oslo".into() }
fn default_true() -> bool { true }

impl Default for Config {
    fn default() -> Self {
        Self {
            location: "Oslo".into(),
            tz_name: default_tz_name(),
            lat: 59.91,
            lon: 10.75,
            tz: 1.0,
            cloud_limit: default_cloud(),
            humidity_limit: default_humidity(),
            temp_limit: default_temp(),
            wind_limit: default_wind(),
            bortle: default_bortle(),
            show_planets: true,
            show_events: true,
            eyepiece_view: false,
            wifi: Default::default(),
            places: Vec::new(),
        }
    }
}

impl Config {
    pub fn load() -> Self {
        let path = config_path();
        if let Ok(data) = std::fs::read_to_string(&path) {
            serde_yaml::from_str(&data).unwrap_or_default()
        } else {
            let cfg = Config::default();
            cfg.save();
            cfg
        }
    }

    /// Move to the place the Wi-Fi network names, and save it, so an
    /// unknown network keeps the last place. Nothing without a `wifi` list.
    pub fn follow_wifi(&mut self) {
        if self.wifi.is_empty() { return; }
        let Some((name, lat, lon)) = ssid().and_then(|s| self.wifi.get(&s)).and_then(|p| place(p)) else { return };
        if (name.as_str(), lat, lon) != (self.location.as_str(), self.lat, self.lon) {
            (self.location, self.lat, self.lon) = (name, lat, lon);
            self.save();
        }
    }

    /// Where astro stands now, as a place.
    pub fn here(&self) -> Place {
        Place { name: self.location.clone(), lat: self.lat, lon: self.lon, tz_name: self.tz_name.clone(), tz: Some(self.tz) }
    }

    /// Put the place astro stands at into the saved list, unless it is
    /// there already. True when the list changed; the caller saves.
    pub fn keep_here(&mut self) -> bool {
        let here = self.here();
        let new = !self.places.iter().any(|p| p.same(&here));
        if new {
            self.places.push(here);
        }
        new
    }

    /// Move to a place. Both it and the place left join the saved list,
    /// so `L` can go back. The caller saves.
    pub fn go_to(&mut self, p: &Place) {
        self.keep_here();
        if !self.places.iter().any(|s| s.same(p)) {
            self.places.push(p.clone());
        }
        (self.location, self.lat, self.lon) = (p.name.clone(), p.lat, p.lon);
        if let Some(tz) = tz_hours(&p.tz_name).or(p.tz) {
            (self.tz, self.tz_name) = (tz, p.tz_name.clone());
        }
    }

    pub fn save(&self) {
        ensure_dir();
        if let Ok(yaml) = serde_yaml::to_string(self) {
            let _ = std::fs::write(config_path(), yaml);
        }
    }
}

/// "Tromsø 69.65 18.96" → its name and place; the name may have spaces.
fn place(s: &str) -> Option<(String, f64, f64)> {
    let mut w = s.trim().rsplitn(3, ' ');
    let (lon, lat, name) = (w.next()?.parse().ok()?, w.next()?.parse().ok()?, w.next()?.trim());
    (!name.is_empty()).then(|| (name.to_string(), lat, lon))
}

/// The Wi-Fi network the laptop is on: the wireless interface from /sys,
/// then one `iw <it> link`, which reads the connection and does not scan.
fn ssid() -> Option<String> {
    let iface = std::fs::read_dir("/sys/class/net").ok()?.flatten()
        .find(|e| e.path().join("wireless").exists())?.file_name();
    let out = std::process::Command::new("iw").arg("dev").arg(&iface).arg("link").output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines()
        .find_map(|l| l.trim().strip_prefix("SSID: ").map(str::to_string))
}

/// Up to nine places whose name starts with `q`, each with its region and
/// country, from Open-Meteo's free place search (GeoNames data, no key).
/// Empty when nothing matches or the network is down.
pub fn search(q: &str) -> Vec<(Place, String)> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(5))
        .timeout_read(std::time::Duration::from_secs(10))
        .build();
    agent.get("https://geocoding-api.open-meteo.com/v1/search")
        .query("name", q).query("count", "9").query("format", "json")
        .set("User-Agent", "astro (github.com/isene/astro)")
        .call().ok()
        .and_then(|r| r.into_json::<serde_json::Value>().ok())
        .map(|v| found(&v))
        .unwrap_or_default()
}

fn found(v: &serde_json::Value) -> Vec<(Place, String)> {
    v["results"].as_array().into_iter().flatten()
        .filter_map(|r| {
            let p = Place {
                name: r["name"].as_str()?.into(),
                lat: r["latitude"].as_f64()?,
                lon: r["longitude"].as_f64()?,
                tz_name: r["timezone"].as_str().unwrap_or("UTC").into(),
                tz: None,
            };
            let about: Vec<&str> = [&r["admin1"], &r["country"]].iter().filter_map(|x| x.as_str()).collect();
            Some((p, about.join(", ")))
        })
        .collect()
}

/// A time zone's offset from UTC now, in hours (1 for Europe/Oslo in
/// winter): one `date` call, made only when astro changes place. None
/// for a zone this machine does not know, since `date` would say UTC.
pub fn tz_hours(name: &str) -> Option<f64> {
    if !std::path::Path::new("/usr/share/zoneinfo").join(name).is_file() {
        return None;
    }
    let out = std::process::Command::new("date").env("TZ", name).arg("+%z").output().ok()?;
    let z = String::from_utf8(out.stdout).ok()?;
    let (h, m): (f64, f64) = (z.get(1..3)?.parse().ok()?, z.get(3..5)?.parse().ok()?);
    Some(if z.starts_with('-') { -(h + m / 60.0) } else { h + m / 60.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn going_to_a_place_saves_it_and_the_place_left() {
        let mut c = Config::default();
        let tromso = Place { name: "Tromsø".into(), lat: 69.65, lon: 18.96, tz_name: "Europe/Oslo".into(), tz: None };
        c.go_to(&tromso);
        assert_eq!((c.location.as_str(), c.lat), ("Tromsø", 69.65));
        assert_eq!(c.places.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Oslo", "Tromsø"]);
        c.go_to(&c.places[0].clone());
        assert_eq!(c.places.len(), 2);
        assert!(!c.keep_here());
        c.places.clear();
        assert!(c.keep_here());
        assert_eq!(c.places[0].name, "Oslo");
        assert!(matches!(tz_hours("Asia/Kolkata"), Some(5.5)));
        assert_eq!(tz_hours("Nowhere/Atlantis"), None);
    }

    #[test]
    fn a_search_answer_reads_as_places() {
        let v = serde_json::json!({"results": [
            {"name": "Tromsø", "latitude": 69.6489, "longitude": 18.955, "timezone": "Europe/Oslo", "admin1": "Troms", "country": "Norway"},
            {"name": "Tromsøya", "latitude": 78.3, "longitude": 12.8, "timezone": "Arctic/Longyearbyen"},
            {"latitude": 1.0}]});
        let f = found(&v);
        assert_eq!(f.len(), 2);
        assert_eq!((f[0].0.name.as_str(), f[0].1.as_str()), ("Tromsø", "Troms, Norway"));
        assert_eq!(f[1].1, "");
        assert!(found(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn a_wifi_place_reads_as_name_and_position() {
        assert_eq!(place("Tromsø 69.65 18.96"), Some(("Tromsø".into(), 69.65, 18.96)));
        assert_eq!(place("Le Havre 49.49 0.11"), Some(("Le Havre".into(), 49.49, 0.11)));
        assert_eq!(place("Oslo"), None);
        assert_eq!(place("69.65 18.96"), None);
    }
}
