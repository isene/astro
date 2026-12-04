
mod aurora;
mod config;
mod date_util;
mod events;
mod gear;
mod images;
mod photo;
mod plan;
mod sky;
#[cfg(not(target_os = "wasi"))]
mod wall;
mod weather;

use crust::{Crust, Cursor, Input, Pane};
use crust::style;
use config::Config;
use std::collections::HashMap;
use std::sync::mpsc;
use weather::{DayForecast, HourPoint};

/// Fetch the weather for every saved place and the aurora forecast, and
/// note each place's time zone offset. A daily job runs this for astro in
/// the browser, which cannot fetch anything itself.
fn refresh() {
    config::ensure_dir();
    let mut cfg = Config::load();
    cfg.keep_here();
    if let Some(tz) = config::tz_hours(&cfg.tz_name) {
        cfg.tz = tz;
    }
    for p in cfg.places.iter_mut() {
        p.tz = config::tz_hours(&p.tz_name).or(p.tz);
        println!("{}: {} days of weather", p.name, weather::fetch_cached(p.lat, p.lon, true).len());
    }
    println!("Aurora: {} Kp values", aurora::fetch_cached(true).len());
    cfg.save();
}

fn main() {
    // --help and --version answer before the TUI touches the terminal.
    // A tool that asks what this is — the fe2o3 launcher's ? popup, a
    // packaging script, a curious shell — should get an answer, not a
    // screen paint.
    if std::env::args().skip(1).any(|a| a == "-h" || a == "--help") {
        println!("astro — Amateur-astronomy companion (Fe2O3 suite)");
        println!();
        println!("Usage: astro                  the app");
        println!("       astro --wall           the living wallpaper for frame: sky, moon, weather, hourly");
        println!("       astro --wall --png F   one wallpaper picture, to file F");
        println!("       astro --refresh        fetch weather for every saved place and the aurora forecast");
        println!();
        println!("Sky mode: weather, ephemeris, observing conditions, sky chart, APOD.");
        println!("Gear mode: telescopes, eyepieces, combinations, observation logs.");
        return;
    }
    if std::env::args().skip(1).any(|a| a == "-v" || a == "--version") {
        println!("astro {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(not(target_os = "wasi"))]
    if args.iter().any(|a| a == "--wall") {
        wall::run(&args);
        return;
    }
    if args.iter().any(|a| a == "--refresh") {
        refresh();
        return;
    }

    config::ensure_dir();
    // Config::load() creates the file with defaults if missing. Detect
    // first run by checking existence BEFORE load.
    let first_run = !config::config_path().exists();
    let mut cfg = Config::load();
    if first_run {
        cfg = first_run_setup(cfg);
        cfg.save();
    }

    Crust::init();
    Crust::set_app_identity("Astro");
    Crust::clear_screen();
    let mut app = App::new(cfg);
    app.fetch_all();
    app.render_all();

    loop {
        // A timer only while a fetch is on its way; else nothing wakes
        // astro but a key.
        let wait = (app.event_rx.is_some() || app.image_rx.is_some()).then_some(1);
        let Some(key) = Input::getchr(wait) else {
            // Idle tick: poll any in-flight async fetches.
            if app.poll_async() {
                app.render_all();
                if app.current_image.is_some() {
                    app.refresh_image();
                }
            }
            app.tick();
            continue;
        };
        // Also poll before handling the key (pick up any newly-ready data),
        // and see whether midnight has passed.
        app.tick();
        if app.poll_async() {
            app.render_all();
            if app.current_image.is_some() {
                app.refresh_image();
            }
        }
        match key.as_str() {
            "q" | "Q" => break,
            "g" | "G" => {
                // Switch to Gear mode. Hand it a snapshot of the
                // current Sky state so its mag-limit column can
                // Bortle-adjust and its observation log can auto-fill
                // date / weather / moon / visible-body context.
                let env = app.build_sky_env();
                app.clear_image();
                if gear::run(env) {
                    break;
                }
                // Resume Sky. Gear overdrew the screen but our panes'
                // prev_frame still says they have content, so a plain
                // render_all would diff-skip rows that match. Wipe
                // screen + invalidate every pane's prev_frame so all
                // content gets redrawn from scratch.
                Crust::clear_screen();
                app.header.full_refresh();
                app.titles.full_refresh();
                app.left.full_refresh();
                app.main_p.full_refresh();
                app.footer.full_refresh();
                app.render_all();
                if app.current_image.is_some() { app.refresh_image(); }
            }
            "T" => { app.show_gear_tonight(); }
            "C-A" => app.claude(),
            "ESC" => { app.hide_image(); }
            "?" => app.show_help(),
            "UP" | "k" => { app.move_row(-1); app.render_all(); }
            "DOWN" | "j" => { app.move_row(1); app.render_all(); }
            "PgUP" | "K" => { app.page_up(); app.render_all(); }
            "PgDOWN" | "J" => { app.page_down(); app.render_all(); }
            "HOME" => { app.go_first(); app.render_all(); }
            "END" => { app.go_last(); app.render_all(); }
            "l" => { app.prompt_loc(); app.render_all(); }
            "L" => { app.pick_place(); app.render_all(); }
            "a" => { app.prompt_lat(); app.render_all(); }
            "o" => { app.prompt_lon(); app.render_all(); }
            "c" => { app.prompt_cloud(); app.render_all(); }
            "h" => { app.prompt_humidity(); app.render_all(); }
            "t" => { app.prompt_temp(); app.render_all(); }
            "w" => { app.prompt_wind(); app.render_all(); }
            "b" => { app.prompt_bortle(); app.render_all(); }
            "e" => { app.show_all_events(); }
            "N" => { app.show_aurora(); }
            "s" => { app.show_sky(); }
            "A" => { if app.current_image.is_some() { app.hide_image(); } else { app.show_apod(); } }
            "ENTER" => { app.refresh_image(); }
            "r" => { app.render_all(); }
            "RESIZE" => app.resize(),
            "R" => { app.fetch_all(); app.render_all(); }
            "W" => { app.cfg.save(); app.footer_say(" Config saved", 46); }
            _ => {}
        }
    }

    app.clear_image();
    app.cfg.save();
    Crust::cleanup();
    Crust::clear_screen();
}

/// How astro opens a Claude session (Ctrl+A, as in every Fe2O3 app).
pub const CLAUDE_INTRO: &str = "I am in astro, my app for planning a night at the telescope. \
    My telescopes and eyepieces are in ~/.astro/gear.json, my settings in ~/.astro/config.yml.";

struct PlanetData {
    table: String,
    mphase: u8,
    mph_s: &'static str,
    bodies: Vec<orbit::BodyObs>,
}

struct App {
    cfg: Config,
    hours: Vec<HourPoint>,
    days: HashMap<String, DayForecast>,
    planets: HashMap<String, PlanetData>,
    events: HashMap<String, events::Event>,
    /// Indices into `self.hours` where the "!" event marker should appear.
    event_marked: std::collections::HashSet<usize>,
    index: usize,
    cols: u16,
    rows: u16,
    header: Pane,
    titles: Pane,
    left: Pane,
    main_p: Pane,
    footer: Pane,
    last_updated: String,
    today: (i32, u32, u32),
    image_display: Option<glow::Display>,
    current_image: Option<std::path::PathBuf>,
    /// The front page's chart as a picture, where the terminal shows images.
    sky_display: Option<glow::Display>,

    /// Async result channels. When a background fetch completes it sends
    /// the result here; the main loop polls and integrates it on the next
    /// render tick.
    event_rx: Option<mpsc::Receiver<HashMap<String, events::Event>>>,
    image_rx: Option<mpsc::Receiver<Option<std::path::PathBuf>>>,

    /// Chart toggles, kept between visits to the sky view.
    sky_opts: sky::Opts,
}

impl App {
    fn new(cfg: Config) -> Self {
        let cfg_bortle = cfg.bortle;
        let mut sky_opts = sky::Opts::for_bortle(cfg_bortle);
        sky_opts.real = cfg.eyepiece_view;
        let (cols, rows) = Crust::terminal_size();
        let today = date_util::today();
        let panes = Self::build_panes(cols, rows);
        Self {
            cfg,
            hours: Vec::new(),
            days: HashMap::new(),
            planets: HashMap::new(),
            events: HashMap::new(),
            event_marked: std::collections::HashSet::new(),
            index: 0,
            cols, rows,
            header: panes.0, titles: panes.1, left: panes.2,
            main_p: panes.3, footer: panes.4,
            last_updated: String::new(),
            today,
            image_display: None,
            sky_display: None,
            current_image: None,
            event_rx: None,
            image_rx: None,
            sky_opts,
        }
    }

    fn build_panes(cols: u16, rows: u16) -> (Pane, Pane, Pane, Pane, Pane) {
        // Astropanel-style: left pane starts at x=2 to give a 1-col left
        // margin and align data rows with the header's leading space.
        // The panes between the top row and the key line are pure black
        // (16), the black of the sky chart.
        let left_w: u16 = 70.min(cols.saturating_sub(20));
        let main_x: u16 = left_w + 4;
        let main_w: u16 = cols.saturating_sub(main_x);
        let content_h: u16 = rows.saturating_sub(3);
        let mut header = Pane::new(1, 1, cols, 1, 255, 236);
        header.wrap = false;
        let mut titles = Pane::new(1, 2, cols, 1, 255, 16);
        titles.wrap = false;
        let mut left = Pane::new(2, 3, left_w, content_h, 248, 16);
        left.wrap = false;
        let mut main_p = Pane::new(main_x, 3, main_w, content_h, 255, 16);
        main_p.wrap = false;
        let mut footer = Pane::new(1, rows, cols, 1, 255, 24);
        footer.wrap = false;
        (header, titles, left, main_p, footer)
    }

    fn tick(&mut self) {
        let now = date_util::today();
        if now != self.today {
            self.today = now;
            self.render_all();
        }
    }

    fn fetch_all(&mut self) {
        self.footer_say("Fetching weather...", 226);
        self.render_footer();
        let days = weather::fetch_cached(self.cfg.lat, self.cfg.lon, false);
        self.hours = days.iter().flat_map(|d| d.hours.clone()).collect();
        for h in &mut self.hours {
            weather::to_local(h, self.cfg.tz);
        }
        self.days = days.into_iter().map(|d| (d.date.clone(), d)).collect();

        // Compute ephemeris per unique date.
        self.planets.clear();
        let dates: Vec<String> = {
            let mut seen: Vec<String> = Vec::new();
            for h in &self.hours {
                if !seen.contains(&h.date) { seen.push(h.date.clone()); }
            }
            seen
        };
        for date in &dates {
            let (y, m, d) = parse_date(date);
            let bodies = orbit::all_bodies(y, m, d, self.cfg.lat, self.cfg.lon, self.cfg.tz);
            let mph = orbit::moon_phase(y, m, d);
            let table = orbit::ephemeris_table(&bodies);
            self.planets.insert(date.clone(), PlanetData {
                table,
                mphase: (mph.illumination * 100.0).round() as u8,
                mph_s: mph.phase_name,
                bodies,
            });
        }

        self.last_updated = now_hhmm();
        if self.hours.is_empty() {
            self.footer_say("Weather fetch failed", 196);
        } else {
            self.footer_say(&format!("Loaded {} hours; events loading...", self.hours.len()), 46);
        }

        // Events: spawn on a background thread, pick up via channel.
        self.spawn_events_fetch();

        // Prune old cached images periodically.
        images::cleanup_cache();
    }

    fn spawn_events_fetch(&mut self) {
        // A browser has no threads and no network.
        if cfg!(target_os = "wasi") { return; }
        let (tx, rx) = mpsc::channel();
        let lat = self.cfg.lat;
        let lon = self.cfg.lon;
        let tz = self.cfg.tz_name.clone();
        std::thread::spawn(move || {
            let ev = events::fetch_events(lat, lon, &tz);
            let _ = tx.send(ev);
        });
        self.event_rx = Some(rx);
    }


    fn spawn_apod_fetch(&mut self) {
        if cfg!(target_os = "wasi") { return; }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(images::fetch_apod());
        });
        self.image_rx = Some(rx);
    }

    /// Poll any in-flight async fetches and apply results when ready.
    /// Returns true if state changed and a re-render is warranted.
    fn poll_async(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = self.event_rx.take() {
            match rx.try_recv() {
                Ok(ev) => {
                    self.events = ev;
                    self.recompute_event_marks();
                    let n = self.events.len();
                    self.footer_say(&format!("Events loaded: {}", n), 46);
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {
                    // Still running: put back.
                    self.event_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }
        if let Some(rx) = self.image_rx.take() {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.current_image = Some(path.clone());
                    self.show_image_path(path);
                    changed = true;
                }
                Ok(None) => {
                    self.footer_say(" Image fetch failed", 196);
                }
                Err(mpsc::TryRecvError::Empty) => {
                    self.image_rx = Some(rx);
                }
                Err(mpsc::TryRecvError::Disconnected) => {}
            }
        }
        changed
    }

    /// For each date with an astronomical event, find the data row whose
    /// hour is the latest hour ≤ event time (so the "!" appears just before
    /// the event time slot). Falls back to the first row of that date when
    /// the event happens before any available data hour for the day.
    fn recompute_event_marks(&mut self) {
        self.event_marked.clear();
        for (date, ev) in &self.events {
            let event_hour: i64 = ev.time.get(..2)
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let mut best: Option<(usize, i64)> = None;
            let mut first_of_date: Option<usize> = None;
            for (i, h) in self.hours.iter().enumerate() {
                if h.date != *date { continue; }
                if first_of_date.is_none() { first_of_date = Some(i); }
                if h.hour <= event_hour {
                    if best.map(|(_, hr)| h.hour > hr).unwrap_or(true) {
                        best = Some((i, h.hour));
                    }
                }
            }
            let pick = best.map(|(i, _)| i).or(first_of_date);
            if let Some(i) = pick {
                self.event_marked.insert(i);
            }
        }
    }


    fn move_row(&mut self, n: i32) {
        let len = self.hours.len();
        if len == 0 { return; }
        let new = self.index as i32 + n;
        self.index = new.rem_euclid(len as i32) as usize;
    }
    fn page_up(&mut self) {
        let h = self.left.h as usize;
        self.index = self.index.saturating_sub(h);
    }
    fn page_down(&mut self) {
        let h = self.left.h as usize;
        self.index = (self.index + h).min(self.hours.len().saturating_sub(1));
    }
    fn go_first(&mut self) { self.index = 0; }
    fn go_last(&mut self) { self.index = self.hours.len().saturating_sub(1); }

    /// A new terminal size (a window resized, a web page gone full
    /// screen): new panes, and everything drawn again.
    fn resize(&mut self) {
        let (cols, rows) = Crust::terminal_size();
        if (cols, rows) == (self.cols, self.rows) {
            return;
        }
        // Pictures go first, while the panes still say where they are.
        self.clear_sky();
        if self.current_image.is_some() { self.clear_image(); }
        (self.cols, self.rows) = (cols, rows);
        (self.header, self.titles, self.left, self.main_p, self.footer) = Self::build_panes(cols, rows);
        Crust::clear_screen();
        self.render_all();
        if self.current_image.is_some() { self.refresh_image(); }
    }

    fn render_all(&mut self) {
        // Don't clear_screen: each pane's refresh() handles its own area via
        // prev_frame diff. Clearing wipes terminal but leaves prev_frame stale,
        // so diff thinks nothing changed and nothing gets redrawn.
        self.render_header();
        self.render_titles();
        self.render_left();
        self.render_main();
        self.render_sky_panel();
        self.render_footer();
    }

    /// Drop the image that is covering the chart and put the sky back.
    fn hide_image(&mut self) {
        if self.current_image.is_none() {
            self.render_footer();
            return;
        }
        self.clear_image();
        self.current_image = None;
        self.main_p.full_refresh();
        self.render_all();
    }

    /// The sky for the selected hour, in the lower half of the main
    /// pane. An image (APOD) takes that space when one is up, so the
    /// chart yields to it until ESC puts the sky back.
    fn render_sky_panel(&mut self) {
        if self.current_image.is_some() {
            self.clear_sky();
            return;
        }
        let Some(h) = self.hours.get(self.index) else { self.clear_sky(); return };
        let (year, month, day) = parse_date(&h.date);
        let at = sky::Moment { year, month, day, hour: h.hour as u32 };
        let (x, y, w, hh) = self.image_rect();
        if hh < 6 || w < 20 {
            self.clear_sky();
            return;
        }
        use std::io::Write;
        let pixels = self.sky_display.get_or_insert_with(glow::Display::new).supported();
        if pixels {
            // Real pixels through glow: the names as text, the chart on
            // top, the new picture replacing the old as it goes up.
            self.wipe_block();
            let pic = sky::picture(at, self.cfg.lat, self.cfg.lon, self.cfg.tz, &self.sky_opts, x, y, w, hh);
            print!("{}", pic.text);
            std::io::stdout().flush().ok();
            if let Some(d) = self.sky_display.as_mut() {
                d.swap_canvas(&pic.canvas, x, y);
            }
        } else {
            self.clear_sky();
            print!("{}", sky::panel(at, self.cfg.lat, self.cfg.lon, self.cfg.tz,
                                    &self.sky_opts, x, y, w, hh));
            std::io::stdout().flush().ok();
        }
    }

    /// Take the front page's chart picture down. Anything that overdraws
    /// the screen calls this first; render_all puts the chart back.
    fn clear_sky(&mut self) {
        if let Some(d) = self.sky_display.as_mut() {
            d.clear_all();
        }
        self.wipe_block();
    }

    /// Blank the chart's block. The names were printed straight to the
    /// screen, not through a pane, so nothing else wipes them.
    fn wipe_block(&mut self) {
        let (x, y, w, h) = self.image_rect();
        if h < 6 || w < 20 {
            return;
        }
        use std::io::Write;
        let blank = " ".repeat(w as usize);
        let mut out = String::from(style::RESET);
        for row in y..y + h {
            out.push_str(&Cursor::at(x, row));
            out.push_str(&blank);
        }
        print!("{out}");
        std::io::stdout().flush().ok();
    }

    /// The part of the main pane below the tables: the sky chart's home,
    /// and where an image goes when one is showing.
    fn image_rect(&self) -> (u16, u16, u16, u16) {
        let top_offset: u16 = 23;
        let bottom_gap: u16 = 1;
        (
            self.main_p.x,
            self.main_p.y + top_offset,
            self.main_p.w.saturating_sub(2),
            self.main_p.h.saturating_sub(top_offset + bottom_gap),
        )
    }

    fn render_header(&mut self) {
        let body_list: String = orbit::BODY_ORDER.iter()
            .map(|b| style::fg(orbit::body_symbol(b), orbit::body_color_256(b)))
            .collect::<Vec<_>>().join(" ");
        let cols_header = format!(
            " YYYY-MM-DD  HH   Cld    Hum    Temp     Wind   ! {}      ",
            body_list
        );
        let (y, m, d) = self.today;
        let local = date_util::now_secs() + date_util::local_tz_offset_secs();
        let (_, _, _, hh, mm, ss) = date_util::ts_to_parts(local);
        let jd = orbit::julian_date_now(y, m, d, hh, mm, ss);
        let right = format!(
            "{} tz{:+} ({}/{})  Bortle {:.1}  Updated {}  JD:{:.5}",
            self.cfg.location,
            self.cfg.tz as i32,
            self.cfg.lat,
            self.cfg.lon,
            self.cfg.bortle,
            self.last_updated,
            jd,
        );
        let text = style::bold(&format!("{}{}", cols_header, right));
        self.header.say(&text);
    }

    fn render_titles(&mut self) {
        // Left-pane column layout (no leading space):
        //   date(10)  + "  " + hour(2) + "  " + cld(4) + "  " + hum(5)
        //   + "  " + temp(6) + "  " + wind(8) + event(3) = 45+3 = 48 cols.
        // Then " {body}" per body starting col 48, so body chars land at
        // cols 49, 51, 53, 55, 57, 59, 61, 63, 65.
        //
        // Title line: limits segment padded to col 48, then the 9 dots
        // prefixed with one space to align with the body columns.

        // Right-align each limit value so it lines up with the corresponding
        // data-row column end (title pane is x=1, data pane is x=2, so title
        // cols are +1 of data cols).
        //   cloud end: title col 20   (4 chars wide)
        //   hum end:   title col 27   (4 chars wide, +3 sep)
        //   temp end:  title col 35   (6 chars wide, +2 sep)
        //   wind end:  title col 45   (5 chars wide, +4 sep)
        let limits_raw = format!(
            "{:>21}{:>7}{:>8}{:>10}",
            format!("<{}%", self.cfg.cloud_limit),
            format!("<{:.0}%", self.cfg.humidity_limit),
            format!(">{:.0}\u{00B0}C", self.cfg.temp_limit),
            format!("<{:.0}m/s", self.cfg.wind_limit),
        );
        // Pad limits to pane col 49, then prefix dots with one space so the
        // first marker lands at pane col 50 (matching data-row body char).
        let limits = pad_right(&limits_raw, 49);
        let dots = " \u{2506} \u{2506} \u{2506} \u{2506} \u{2506} \u{2506} \u{2506} \u{2506} \u{2506}";

        // Current selection info
        let (date_s, hour_s, cond_col) = match self.hours.get(self.index) {
            Some(h) => {
                let color = self.cond_color_for(h);
                (h.date.clone(), h.hour_str.clone(), color)
            }
            None => ("".into(), "".into(), 244),
        };
        let weekday = if !date_s.is_empty() {
            let (y, m, d) = parse_date(&date_s);
            date_util::weekday_short(date_util::weekday(y, m, d)).to_string()
        } else { String::new() };

        let moon = self.hours.get(self.index)
            .and_then(|h| self.planets.get(&h.date))
            .map(|p| format!("  Moon: {} ({}%)", p.mph_s, p.mphase))
            .unwrap_or_default();

        let selection = style::bold(&style::fg(
            &format!("{} ({}) {}:00", date_s, weekday, hour_s),
            cond_col,
        ));
        let limits_part = style::fg(&limits, 244);
        let dots_part = style::fg(dots, 244);
        let moon_part = style::fg(&moon, 244);

        let line = format!("{}{}      {}{}", limits_part, dots_part, selection, moon_part);
        self.titles.say(&line);
    }

    fn cond_color_for(&self, h: &HourPoint) -> u8 {
        let points = weather::condition_points(
            h.cloud, h.humidity, h.temp, h.wind,
            self.cfg.cloud_limit, self.cfg.humidity_limit,
            self.cfg.temp_limit, self.cfg.wind_limit);
        weather::condition_color(points)
    }

    fn render_left(&mut self) {
        let mut lines = Vec::new();
        let mut prev_date = String::new();
        for (i, h) in self.hours.iter().enumerate() {
            let color = self.cond_color_for(h);
            let date_s = if h.date == prev_date { "          ".to_string() } else { h.date.clone() };
            prev_date = h.date.clone();

            let row_base = format!(
                "{}  ",
                date_s,
            );
            let mut row = style::fg(&row_base, color);

            let core = format!(
                "{}  {:>4}  {:>5}  {:>6}  {:>8}",
                h.hour_str,
                format!("{}%", h.cloud),
                format!("{}%", h.humidity as i64),
                format!("{:.1}\u{00B0}C", h.temp),
                format!("{:.1}({})", h.wind, h.wind_dir_name),
            );
            let core = if i == self.index {
                style::fg(&style::underline(&core), color)
            } else {
                style::fg(&core, color)
            };
            row.push_str(&core);

            // Event marker: shown on the row that owns the event's time slot
            // (latest hour ≤ event time, or first row of that date).
            let marked = self.event_marked.contains(&i);
            row.push_str(&style::fg(
                if marked { "  !" } else { "   " },
                color,
            ));

            // Visibility bars for each body
            if let Some(pd) = self.planets.get(&h.date) {
                for (j, body) in orbit::BODY_ORDER.iter().enumerate() {
                    let block_char = if j < 2 { "\u{2588}" } else { "\u{2503}" };
                    let above = pd.bodies.iter()
                        .find(|b| b.name == *body)
                        .map(|b| orbit::is_above(b.rise_h, b.set_h, b.always_up, b.never_up, h.hour as f64))
                        .unwrap_or(false);
                    if above {
                        let color_hex = if *body == "moon" {
                            orbit::moon_phase_gray(pd.mphase)
                        } else {
                            orbit::body_color_hex(body).to_string()
                        };
                        let c = orbit::hex_to_256(&color_hex);
                        row.push(' ');
                        row.push_str(&style::fg(block_char, c));
                    } else {
                        row.push_str("  ");
                    }
                }
            }

            lines.push(row);
        }

        // Center the selection
        let total = lines.len();
        let height = self.left.h as usize;
        let top = if total <= height { 0 } else {
            let half = height / 2;
            if self.index < half { 0 }
            else if self.index + half >= total { total - height }
            else { self.index - half }
        };

        self.left.set_text(&lines.join("\n"));
        self.left.ix = top;
        self.left.full_refresh();
    }

    fn render_main(&mut self) {
        let Some(h) = self.hours.get(self.index).cloned() else {
            self.main_p.set_text("");
            self.main_p.full_refresh();
            return;
        };

        let fog_s = if h.fog <= 0.0 { "-".into() } else { format!("{}%", h.fog as i64) };
        let uv_s = if h.uv == 0.0 { "-".into() } else { format!("{:.1}", h.uv) };
        // Compress the six weather lines into a 3x2 table so the
        // (optional) sky chart / APOD image doesn't crash into the text.
        let left = [
            format!("Clouds:    {}% (low/high {}/{})", h.cloud, h.cloud_low, h.cloud_high),
            format!("Humidity:  {}% (fog {})", h.humidity as i64, fog_s),
            format!("Wind:      {} m/s dir {} gusts {}", h.wind, h.wind_dir_name, h.gust),
        ];
        let right = [
            format!("Temp:      {}\u{00B0}C (dew {}\u{00B0}C)", h.temp, h.dew_point),
            format!("Pressure:  {} hPa", h.pressure as i64),
            format!("UV index:  {}", uv_s),
        ];
        let col_w = left.iter().map(|s| s.chars().count()).max().unwrap_or(0) + 4;
        let mut info = String::new();
        for (l, r) in left.iter().zip(right.iter()) {
            let pad = col_w.saturating_sub(l.chars().count());
            info.push_str(l);
            info.push_str(&" ".repeat(pad));
            info.push_str(r);
            info.push('\n');
        }

        let mut buf = String::new();
        buf.push('\n'); // one row of padding above
        buf.push_str(&style::fg(&info, 230));
        buf.push('\n');

        if let Some(pd) = self.planets.get(&h.date) {
            buf.push_str(&pd.table);
        } else {
            buf.push_str(&format!("No ephemeris data for {}\n", h.date));
        }

        // Event for this date - always colored with the row's condition color
        // (matches astropanel behavior so events stand out visually).
        if let Some(ev) = self.events.get(&h.date) {
            buf.push('\n');
            let col = self.cond_color_for(&h);
            buf.push_str(&style::fg(&format!("@ {}: {}", ev.time, ev.event), col));
            buf.push('\n');
            buf.push_str(&style::fg(&ev.link, col));
            buf.push('\n');
        } else {
            // No notable astronomical event for this date — fall back to a
            // locally-computed "tonight" summary so the user always sees
            // something sky-relevant. Cheap (no network).
            let (y, m, d) = parse_date(&h.date);
            let summary = orbit::tonight_summary(
                y, m, d, self.cfg.lat, self.cfg.lon, self.cfg.tz, self.cfg.bortle,
            );
            buf.push('\n');
            buf.push_str(&style::fg(&summary, 245));
        }

        self.main_p.set_text(&buf);
        self.main_p.ix = 0;
        self.main_p.full_refresh();
    }

    fn render_footer(&mut self) {
        let cmds = "?=Help g=Gear T=Tonight-gear L=Places l=Loc a=Lat o=Lon c=Cloud h=Hum t=Temp w=Wind b=Bortle e=Events s=Sky A=APOD r=Redraw R=Refetch W=Write q=Quit";
        self.footer.say(&crust::with_version(cmds, self.footer.w as usize, "astro", env!("CARGO_PKG_VERSION")));
    }

    fn footer_say(&mut self, msg: &str, color: u8) {
        self.footer.say(&style::fg(msg, color));
    }

    /// The sky for the selected hour, full screen: real pixels where the
    /// terminal shows images, braille elsewhere.
    ///
    /// The chart owns the keyboard while it is up and hands back the
    /// hour the user left on, so walking the night in the chart moves
    /// the left pane with it.
    fn show_sky(&mut self) {
        if self.hours.is_empty() {
            self.footer_say(" No hours loaded yet", 196);
            return;
        }
        let moments: Vec<sky::Moment> = self
            .hours
            .iter()
            .map(|h| {
                let (year, month, day) = parse_date(&h.date);
                sky::Moment { year, month, day, hour: h.hour as u32 }
            })
            .collect();
        // Kitty draws images above text, so an image left on screen
        // would sit on top of the chart.
        self.clear_image();
        let place = self.cfg.location.clone();
        self.index = sky::run(
            &moments, self.index, self.cfg.lat, self.cfg.lon, self.cfg.tz,
            &place, &mut self.sky_opts, &mut self.image_display,
        );
        if self.cfg.eyepiece_view != self.sky_opts.real {
            self.cfg.eyepiece_view = self.sky_opts.real;
            self.cfg.save();
        }
        // Same resume dance as Gear mode: the panes' prev_frame still
        // claims the old content, so a plain render would diff-skip the
        // rows the chart overwrote.
        Crust::clear_screen();
        self.header.full_refresh();
        self.titles.full_refresh();
        self.left.full_refresh();
        self.main_p.full_refresh();
        self.footer.full_refresh();
        self.render_all();
        // The chart painted over the whole screen, so whatever image was
        // up before goes back up, the way it does leaving Gear mode.
        if self.current_image.is_some() {
            self.refresh_image();
        }
    }



    /// Fetch and display the NASA APOD (cached per day).
    fn show_apod(&mut self) {
        if let Some(path) = images::apod_cached() {
            self.show_image_path(path);
            return;
        }
        self.footer_say(" Fetching APOD...", 226);
        self.render_footer();
        self.spawn_apod_fetch();
    }

    /// Redraw the currently displayed image (astropanel ENTER behavior).
    fn refresh_image(&mut self) {
        if let Some(path) = self.current_image.clone() {
            self.show_image_path(path);
        }
    }

    fn show_image_path(&mut self, path: std::path::PathBuf) {
        self.clear_image();

        if !path.exists() {
            self.footer_say(" Image file missing", 196);
            return;
        }

        let display = glow::Display::new();
        if !display.supported() {
            self.footer_say(" Image display not supported in this terminal", 196);
            return;
        }

        // The lower portion of the main pane, the same rectangle the
        // sky chart draws into.
        let (img_x, img_y, img_w, img_h) = self.image_rect();

        if img_h < 4 {
            self.footer_say(" Not enough room for image", 196);
            return;
        }

        self.image_display = Some(display);
        if let Some(ref mut disp) = self.image_display {
            disp.show(path.to_string_lossy().as_ref(), img_x, img_y, img_w, img_h);
        }
        self.current_image = Some(path);
        self.footer_say(" Press ENTER to refresh, any other key continues", 46);
    }

    fn clear_image(&mut self) {
        self.clear_sky();
        if let Some(ref mut disp) = self.image_display {
            disp.clear(self.main_p.x, self.main_p.y, self.main_p.w, self.main_p.h,
                self.cols, self.rows);
        }
        self.image_display = None;
    }

    /// Ctrl+A, as in every Fe2O3 app: a Claude session about the front
    /// page, the forecast and the selected hour.
    fn claude(&mut self) {
        let had_image = self.current_image.is_some();
        if had_image { self.clear_image(); }
        self.clear_sky();
        let started = crust::claude_session("Astro", CLAUDE_INTRO, &self.claude_context());
        Crust::clear_screen();
        self.header.full_refresh();
        self.titles.full_refresh();
        self.left.full_refresh();
        self.main_p.full_refresh();
        self.footer.full_refresh();
        self.render_all();
        if self.current_image.is_some() { self.refresh_image(); }
        if !started { self.footer_say(" claude is not on the PATH", 196); }
    }

    fn claude_context(&self) -> String {
        let plain = |p: &Pane| crust::strip_ansi(p.text());
        let c = &self.cfg;
        let mut ctx = format!(
            "Sky mode, the front page. {} (lat {:.2}, lon {:.2}), Bortle {:.1}.\n\
             A good hour has clouds under {}%, humidity under {}%, over {}°C and wind under {} m/s.\n",
            c.location, c.lat, c.lon, c.bortle, c.cloud_limit, c.humidity_limit, c.temp_limit, c.wind_limit,
        );
        if let Some(h) = self.hours.get(self.index) {
            ctx.push_str(&format!("\nThe selected hour: {} {}:00\n", h.date, h.hour_str));
        }
        ctx.push_str(&format!("{}\n{}\n", plain(&self.header), plain(&self.main_p)));
        ctx.push_str(&format!("\nThe forecast, one row per hour:\n{}\n{}\n", plain(&self.titles), plain(&self.left)));
        ctx
    }

    fn show_help(&mut self) {
        let help = "\n  \
            astro v0.1.x — Sky mode\n  \
            Plan your observations with weather, ephemeris and events.\n  \
            Press g to flip into Gear mode (telescope / eyepiece catalog).\n\n  \
            NAVIGATION\n  \
              UP / DOWN, k / j      Move row\n  \
              PgUP / PgDOWN, K / J  Page\n  \
              HOME / END            First / last hour\n\n  \
            VIEW\n  \
              g       Switch to Gear mode\n  \
              T       Tonight's gear suggestions (for currently-visible bodies)\n  \
              Ctrl-A  Ask Claude about what is on screen (in any mode)\n  \
              s       Sky chart for the selected hour (drawn here)\n  \
                        ←/→ hour · ↑/↓ day · c lines · n names · +/- magnitude\n  \
              A       Astronomy Picture of the Day; A again or ESC puts the sky back\n  \
              ENTER   Refresh current image\n  \
              e       Show all upcoming astronomical events\n  \
              N       Northern lights: the next three nights, hour by hour\n  \
              r       Redraw all panes\n  \
              R       Refetch weather + events\n\n  \
            CONFIG (saved with W)\n  \
              L       Places: go to a saved one, or search for one by name\n  \
              l       Location name\n  \
              a / o   Latitude / longitude\n  \
              c       Cloud-cover limit (%)\n  \
              h       Humidity limit (%)\n  \
              t       Temperature lower limit (°C)\n  \
              w       Wind limit (m/s)\n  \
              b       Bortle scale (1–9)\n  \
              W       Save config to ~/.astro/config.yml\n\n  \
              ?       This help\n  \
              q / Q   Quit\n\n  \
            ESC or q closes this popup.";
        // Kitty places images at z=1 which sits above text, so the popup
        // would appear behind the APOD image. Remember whether an
        // image was showing, hide it for the duration of the popup, then
        // restore on dismiss.
        let had_image = self.current_image.is_some();
        if had_image { self.clear_image(); }
        self.clear_sky();
        let (cols, rows) = Crust::terminal_size();
        let w = cols.saturating_sub(8).min(78);
        let h = rows.saturating_sub(4).min(34);
        let mut popup = crust::Popup::centered(w, h, 252, 234);
        popup.pane.fg = 252;
        popup.pane.bg = 234;
        popup.view(help);
        // Wipe the entire screen — popup border and any popup content
        // sitting in the gaps between panes (cols outside left/main_p,
        // bottom rows below footer) wouldn't be cleaned by per-pane
        // refresh otherwise. full_refresh on each pane invalidates its
        // prev_frame so render_all definitely repaints.
        Crust::clear_screen();
        self.header.full_refresh();
        self.titles.full_refresh();
        self.left.full_refresh();
        self.main_p.full_refresh();
        self.footer.full_refresh();
        self.render_all();
        if self.current_image.is_some() { self.refresh_image(); }
    }

    /// Build a snapshot of Sky-mode state for Gear mode to consume
    /// (Bortle-aware mag limit + observation-log auto-fill).
    fn build_sky_env(&self) -> gear::SkyEnv {
        let h = match self.hours.get(self.index) {
            Some(h) => h,
            None => return gear::SkyEnv::default(),
        };
        let pd = self.planets.get(&h.date);
        let moon_summary = pd.map(|p| format!("{} {}%", p.mph_s, p.mphase))
            .unwrap_or_default();
        let visible_bodies = pd.map(|p| {
            let names: Vec<String> = p.bodies.iter()
                .filter(|b| {
                    orbit::is_above(b.rise_h, b.set_h, b.always_up, b.never_up,
                        h.hour as f64)
                })
                .filter(|b| b.name != "sun" && b.name != "moon")
                .map(|b| orbit::body_display(b.name).to_string())
                .collect();
            names.join(", ")
        }).unwrap_or_default();
        let weather = format!(
            "{:.1}°C  clouds {}%  hum {}%  wind {:.1} m/s {}",
            h.temp, h.cloud, h.humidity as i64, h.wind, h.wind_dir_name,
        );
        gear::SkyEnv {
            date: h.date.clone(),
            hour_str: h.hour_str.clone(),
            location: self.cfg.location.clone(),
            bortle: self.cfg.bortle,
            moon_summary,
            weather,
            visible_bodies,
            lat: self.cfg.lat,
            lon: self.cfg.lon,
            tz: self.cfg.tz,
            hour: h.hour as u32,
        }
    }

    /// Cross-mode feature: enumerate currently-visible bodies × user's
    /// gear catalog and surface the best telescope+eyepiece combos for
    /// each. Triggered by `T` in Sky mode.
    fn show_gear_tonight(&mut self) {
        let h = match self.hours.get(self.index).cloned() {
            Some(h) => h,
            None => return,
        };
        let pd = match self.planets.get(&h.date) {
            Some(p) => p,
            None => return,
        };
        let store = gear::data::Store::load();

        let mut buf = String::new();
        buf.push_str(&format!(
            " Tonight's gear suggestions  ({} {}:00, lat {:.2}°)\n\n",
            h.date, h.hour_str, self.cfg.lat,
        ));

        if store.telescopes.is_empty() || store.eyepieces.is_empty() {
            buf.push_str("\n  Your gear catalog is empty.\n  \
                Press g to switch to Gear mode, then t / e to add\n  \
                a telescope and an eyepiece. Then come back here.\n");
        } else {
            // Filter to bodies above the horizon at the selected hour.
            let visible: Vec<&orbit::BodyObs> = pd.bodies.iter()
                .filter(|b| {
                    orbit::is_above(b.rise_h, b.set_h, b.always_up, b.never_up,
                        h.hour as f64)
                })
                .collect();
            if visible.is_empty() {
                buf.push_str("\n  No bodies above the horizon at this hour.\n");
            } else {
                for b in &visible {
                    let display_name = orbit::body_display(b.name);
                    buf.push_str(&format!("\n  {}  rises {} sets {}\n",
                        display_name, b.rise, b.set));
                    for t in &store.telescopes {
                        for e in &store.eyepieces {
                            let m = gear::optics::magx(t.tfl, e.fl);
                            let tfov = gear::optics::tfov(t.tfl, e.fl, e.afov);
                            let pupil = gear::optics::pupl(t.app, t.tfl, e.fl);
                            let max_useful = gear::optics::maxx(t.app);
                            let warn = if m > max_useful { " ⚠" } else { "" };
                            buf.push_str(&format!(
                                "    {} + {}: {:.0}x  TFOV {:.2}°  exit pupil {:.1}mm{}\n",
                                t.name, e.name, m, tfov, pupil, warn,
                            ));
                        }
                    }
                }
            }
        }

        buf.push_str("\n  ESC or q closes this popup.\n");

        // Image conflict (kitty z=1) — hide image during the popup.
        let had_image = self.current_image.is_some();
        if had_image { self.clear_image(); }
        self.clear_sky();

        let (cols, rows) = Crust::terminal_size();
        let w = cols.saturating_sub(8).min(80);
        let h_pop = rows.saturating_sub(4).min(36);
        let mut popup = crust::Popup::centered(w, h_pop, 252, 234);
        popup.view(&buf);

        Crust::clear_screen();
        self.header.full_refresh();
        self.titles.full_refresh();
        self.left.full_refresh();
        self.main_p.full_refresh();
        self.footer.full_refresh();
        self.render_all();
        if had_image { self.refresh_image(); }
    }

    /// The aurora view in the main pane, until a key is pressed. NOAA is
    /// asked only here, at most once in three hours.
    fn show_aurora(&mut self) {
        self.footer_say("Fetching the aurora forecast...", 226);
        self.render_footer();
        let kp = aurora::fetch_cached(false);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let (text, scene) = aurora::view(&self.cfg.location, self.cfg.lat, self.cfg.lon, self.cfg.tz, &self.hours, &kp, now, self.main_p.w, self.cfg.cloud_limit);
        let had_image = self.current_image.is_some();
        if had_image { self.clear_image(); }
        self.clear_sky();
        self.footer_say(if kp.is_empty() { "No Kp forecast" } else { "Aurora: any key goes back" }, 46);
        self.render_footer();
        self.main_p.set_text(&text);
        self.main_p.ix = 0;
        self.main_p.full_refresh();
        self.aurora_art(&text, scene);
        let key = Input::getchr(None);
        self.clear_sky();
        self.main_p.full_refresh();
        self.render_all();
        if self.current_image.is_some() { self.refresh_image(); }
        if key.as_deref() == Some("RESIZE") { self.resize(); }
    }

    /// Tonight's aurora as a picture, in the rows the text leaves free.
    fn aurora_art(&mut self, text: &str, scene: aurora::Scene) {
        let w = self.main_p.w.saturating_sub(2);
        let used: usize = text.lines().map(|l| crust::display_width(l).max(1).div_ceil(self.main_p.w.max(1) as usize)).sum();
        let top = used as u16 + 1;
        let h = self.main_p.h.saturating_sub(top + 1);
        if h < 5 || w < 20 { return; }
        let (x, y) = (self.main_p.x, self.main_p.y + top);
        let d = self.sky_display.get_or_insert_with(glow::Display::new);
        if d.supported() {
            d.swap_canvas(&aurora::art(scene, w, h, None), x, y);
        }
    }

    /// `L`: the saved places, numbered. A number goes there, -number
    /// forgets one, and other text searches for places by that name.
    fn pick_place(&mut self) {
        self.clear_sky();
        // The place astro stands at is always in the list, so it can be
        // come back to.
        if self.cfg.keep_here() { self.cfg.save(); }
        let mut found: Vec<(config::Place, String)> = Vec::new();
        let mut note = (String::new(), 208);
        loop {
            let here = self.cfg.here();
            let mut text = format!("{}\n\nNow at {} ({:.2}, {:.2}, {}).\n\n",
                style::bold("Places"), style::fg(&self.cfg.location, 226), self.cfg.lat, self.cfg.lon, self.cfg.tz_name);
            if !note.0.is_empty() {
                text += &format!("{}\n\n", style::fg(&note.0, note.1));
            }
            let rows: Vec<(config::Place, String)> = if found.is_empty() {
                self.cfg.places.iter().map(|p| (p.clone(), String::new())).collect()
            } else {
                found.clone()
            };
            let nw = rows.iter().map(|r| r.0.name.chars().count()).max().unwrap_or(0);
            let tw = rows.iter().map(|r| r.0.tz_name.len()).max().unwrap_or(0);
            for (i, (p, about)) in rows.iter().enumerate() {
                let name = format!("{:<nw$}", p.name);
                let name = if p.same(&here) { style::fg(&name, 226) } else { name };
                text += &format!("{}  {name} {:>7.2} {:>8.2}  {}  {}\n", style::fg(&format!("{:>3}", i + 1), 45),
                    p.lat, p.lon, style::fg(&format!("{:<tw$}", p.tz_name), 244), style::fg(about, 109));
            }
            self.main_p.set_text(&text);
            self.main_p.ix = 0;
            self.main_p.full_refresh();
            let ask = if found.is_empty() { "Number to go there, -number to forget it, or a name to search: " }
                      else { "Number to go there, or another name to search: " };
            let Some(s) = self.footer.ask_or_cancel(ask, "") else { break };
            let s = s.trim();
            if s.is_empty() { break; }
            // Digits pick from the list and never search; the list starts at 1.
            let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
            let number = |t: &str| t.parse::<usize>().ok().and_then(|n| n.checked_sub(1));
            if let Some(n) = s.strip_prefix('-').filter(|t| digits(t)) {
                match number(n) {
                    Some(i) if found.is_empty() && i < self.cfg.places.len() => {
                        self.cfg.places.remove(i);
                        self.cfg.save();
                        note = (String::new(), 208);
                    }
                    _ => note = (format!("No place {n} to forget."), 208),
                }
                continue;
            }
            if digits(s) {
                match number(s).and_then(|i| rows.get(i)).map(|r| r.0.clone()) {
                    Some(p) => {
                        self.cfg.go_to(&p);
                        self.cfg.save();
                        self.fetch_all();
                        break;
                    }
                    None => note = (format!("No place {s}: the list starts at 1."), 208),
                }
                continue;
            }
            self.footer_say(&format!("Searching for {s}..."), 226);
            self.render_footer();
            found = config::search(s);
            note = if found.is_empty() { (format!("Nothing found for \"{s}\" (or no network)."), 208) }
                   else { (format!("Places named \"{s}\":"), 46) };
        }
        self.main_p.full_refresh();
    }

    fn show_all_events(&mut self) {
        let mut buf = String::from("Upcoming events:\n\n");
        let mut dates: Vec<&String> = self.events.keys().collect();
        dates.sort();
        for d in dates {
            let ev = &self.events[d];
            buf.push_str(&format!("{} {}  {}\n  {}\n\n", d, ev.time, ev.event, ev.link));
        }
        self.main_p.set_text(&buf);
        self.main_p.ix = 0;
        self.main_p.full_refresh();
        let _ = Input::getchr(None);
        self.render_main();
    }

    fn prompt_loc(&mut self) {
        let s = self.footer.ask("Loc? ", &self.cfg.location);
        if !s.trim().is_empty() { self.cfg.location = s.trim().into(); }
    }

    fn prompt_lat(&mut self) {
        let s = self.footer.ask("Lat? (-90..90) ", &self.cfg.lat.to_string());
        if let Ok(v) = s.trim().parse::<f64>() {
            if (-90.0..=90.0).contains(&v) { self.cfg.lat = v; self.fetch_all(); }
        }
    }
    fn prompt_lon(&mut self) {
        let s = self.footer.ask("Lon? (-180..180) ", &self.cfg.lon.to_string());
        if let Ok(v) = s.trim().parse::<f64>() {
            if (-180.0..=180.0).contains(&v) { self.cfg.lon = v; self.fetch_all(); }
        }
    }
    fn prompt_cloud(&mut self) {
        let s = self.footer.ask("Maximum Cloud coverage? ", &self.cfg.cloud_limit.to_string());
        if let Ok(v) = s.trim().parse::<i64>() { self.cfg.cloud_limit = v; }
    }
    fn prompt_humidity(&mut self) {
        let s = self.footer.ask("Maximum Humidity? ", &self.cfg.humidity_limit.to_string());
        if let Ok(v) = s.trim().parse::<f64>() { self.cfg.humidity_limit = v; }
    }
    fn prompt_temp(&mut self) {
        let s = self.footer.ask("Minimum Temperature? ", &self.cfg.temp_limit.to_string());
        if let Ok(v) = s.trim().parse::<f64>() { self.cfg.temp_limit = v; }
    }
    fn prompt_wind(&mut self) {
        let s = self.footer.ask("Maximum Wind? ", &self.cfg.wind_limit.to_string());
        if let Ok(v) = s.trim().parse::<f64>() { self.cfg.wind_limit = v; }
    }
    fn prompt_bortle(&mut self) {
        let s = self.footer.ask("Bortle? (1..9) ", &self.cfg.bortle.to_string());
        if let Ok(v) = s.trim().parse::<f64>() {
            if (1.0..=9.0).contains(&v) { self.cfg.bortle = v; self.sky_opts.bortle = v; }
        }
    }
}

fn parse_date(s: &str) -> (i32, u32, u32) {
    let parts: Vec<&str> = s.split('-').collect();
    let y: i32 = parts.first().and_then(|p| p.parse().ok()).unwrap_or(2000);
    let m: u32 = parts.get(1).and_then(|p| p.parse().ok()).unwrap_or(1);
    let d: u32 = parts.get(2).and_then(|p| p.parse().ok()).unwrap_or(1);
    (y, m, d)
}

fn pad_right(s: &str, width: usize) -> String {
    let w = crust::display_width(s);
    if w >= width { return s.to_string(); }
    format!("{}{}", s, " ".repeat(width - w))
}

/// Interactive first-run setup. Prompts the user for location, lat/lon,
/// timezone, and observation limits before Crust takes over the screen.
fn first_run_setup(mut cfg: Config) -> Config {
    use std::io::{self, BufRead, Write};
    let stdin = io::stdin();
    let mut lock = stdin.lock();
    let stdout = io::stdout();

    println!("\nastro: first-run setup (press Enter to accept defaults)\n");

    let prompt = |label: &str, default: &str, out: &mut io::StdoutLock, rd: &mut io::StdinLock| -> String {
        print!("  {} [{}]: ", label, default);
        let _ = out.flush();
        let mut s = String::new();
        if rd.read_line(&mut s).is_err() { return default.to_string(); }
        let t = s.trim();
        if t.is_empty() { default.to_string() } else { t.to_string() }
    };

    let mut out = stdout.lock();
    cfg.location = prompt("Location name (display)", &cfg.location, &mut out, &mut lock);
    cfg.tz_name = prompt("Timezone (Cont/City, e.g. Europe/Oslo)", &cfg.tz_name, &mut out, &mut lock);
    let lat_s = prompt("Latitude (-90..90)", &cfg.lat.to_string(), &mut out, &mut lock);
    if let Ok(v) = lat_s.parse::<f64>() {
        if (-90.0..=90.0).contains(&v) { cfg.lat = v; }
    }
    let lon_s = prompt("Longitude (-180..180)", &cfg.lon.to_string(), &mut out, &mut lock);
    if let Ok(v) = lon_s.parse::<f64>() {
        if (-180.0..=180.0).contains(&v) { cfg.lon = v; }
    }
    let tz_s = prompt("Timezone offset hours (e.g. 1 for CET)", &cfg.tz.to_string(), &mut out, &mut lock);
    if let Ok(v) = tz_s.parse::<f64>() { cfg.tz = v; }
    let cloud_s = prompt("Cloud coverage limit %", &cfg.cloud_limit.to_string(), &mut out, &mut lock);
    if let Ok(v) = cloud_s.parse::<i64>() { cfg.cloud_limit = v; }
    let hum_s = prompt("Humidity limit %", &cfg.humidity_limit.to_string(), &mut out, &mut lock);
    if let Ok(v) = hum_s.parse::<f64>() { cfg.humidity_limit = v; }
    let temp_s = prompt("Minimum temperature °C", &cfg.temp_limit.to_string(), &mut out, &mut lock);
    if let Ok(v) = temp_s.parse::<f64>() { cfg.temp_limit = v; }
    let wind_s = prompt("Wind limit m/s", &cfg.wind_limit.to_string(), &mut out, &mut lock);
    if let Ok(v) = wind_s.parse::<f64>() { cfg.wind_limit = v; }
    let bortle_s = prompt("Bortle scale (1..9)", &cfg.bortle.to_string(), &mut out, &mut lock);
    if let Ok(v) = bortle_s.parse::<f64>() {
        if (1.0..=9.0).contains(&v) { cfg.bortle = v; }
    }

    println!("\n  Config saved to ~/.astro/config.yml");
    println!("  Starting astro...\n");
    cfg
}

fn now_hhmm() -> String {
    let local = date_util::now_secs() + date_util::local_tz_offset_secs();
    let (_, _, _, h, m, _) = date_util::ts_to_parts(local);
    format!("{:02}:{:02}", h, m)
}
