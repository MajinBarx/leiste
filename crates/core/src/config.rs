//! Settings. One TOML file; anything missing or wrong falls back to its default.
use crate::color::Color;
use crate::feeds::Town;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

macro_rules! choice {
    ($(#[$m:meta])* $n:ident { $($v:ident),+ }) => {
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $n { #[default] $($v),+ }
        impl $n { pub const ALL: &'static [$n] = &[$($n::$v),+]; }
    };
}

choice!(Edge { Bottom, Top });
choice!(
    /// Which open apps the bar of a screen shows, when there is one on every screen. `MainAndOwn`: all of them on the
    /// main one, elsewhere those with a window there. `Own`: on each those with a window there; pins stay on the main one.
    AppsOn { Everywhere, MainAndOwn, Own }
);
choice!(
    /// When the bar leaves by itself.
    Hide { Never, Covered, Always }
);
choice!(
    /// What the disk island tells: the space that is left, or how busy the drive is.
    DiskShows { Free, Activity }
);
choice!(
    /// What the Start button shows. `Picture` is the one under `Bar::START` in `icons`.
    StartMark { Drop, Windows, Dots, Picture }
);
choice!(Glass { Live, Wallpaper, Solid });
choice!(Theme { Dark, Light, Auto });
choice!(MotionStyle { Springy, Calm });
choice!(MotionSpeed { Normal, Relaxed, Snappy });
choice!(Clock { Auto, H24, H12 });
choice!(Units { Celsius, Fahrenheit });
choice!(Size { Normal, Small, Large, Larger });
choice!(Engine { Google, DuckDuckGo, Bing, Brave });

impl Size {
    pub fn factor(self) -> f32 {
        match self {
            Size::Small => 0.88,
            Size::Normal => 1.0,
            Size::Large => 1.14,
            Size::Larger => 1.3,
        }
    }
}

impl Engine {
    pub fn url(self, q: &str) -> String {
        let base = match self {
            Engine::Google => "https://www.google.com/search?q=",
            Engine::DuckDuckGo => "https://duckduckgo.com/?q=",
            Engine::Bing => "https://www.bing.com/search?q=",
            Engine::Brave => "https://search.brave.com/search?q=",
        };
        format!("{base}{}", crate::search::encode(q))
    }
    pub fn name(self) -> &'static str {
        match self {
            Engine::Google => "Google",
            Engine::DuckDuckGo => "DuckDuckGo",
            Engine::Bing => "Bing",
            Engine::Brave => "Brave",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Island {
    Status,
    Pill,
    Apps,
    Memory,
    Cpu,
    Disk,
    Network,
    ScreenTime,
    Wallpaper,
    Tray,
    ShowDesktop,
}

impl Island {
    pub const ALL: &'static [Island] =
        &[Island::Status, Island::Pill, Island::Apps, Island::Memory, Island::Cpu, Island::Disk, Island::Network, Island::ScreenTime, Island::Wallpaper, Island::Tray, Island::ShowDesktop];
    /// The pill and the apps are the bar itself; the rest can be switched off.
    pub fn fixed(self) -> bool {
        matches!(self, Island::Pill | Island::Apps | Island::Status)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub general: General,
    pub look: Look,
    pub bar: Bar,
    pub home: Home,
    pub weather: WeatherCfg,
    pub search: SearchCfg,
    pub alerts: Alerts,
    pub games: Games,
    pub feeds: Feeds,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct General {
    /// `auto`, or the code of one of the languages in `i18n`.
    pub language: String,
    pub name: String,
    pub size: Size,
    pub replace_taskbar: bool,
    pub win_key: bool,
    pub alt_tab: bool,
    pub media_keys: bool,
    /// Win+V opens our list of copied things.
    pub clips_key: bool,
    /// Print Screen and Win+Shift+S open our own screenshot.
    pub shot_key: bool,
    /// Videos of the screen have the sound of the computer in them.
    pub record_sound: bool,
    pub clock: Clock,
    pub week_starts_monday: bool,
    pub welcomed: bool,
    /// Folders open in our own windows.
    pub files: bool,
    /// Videos, music and pictures open in our own player.
    pub player: bool,
    /// Ask GitHub for new versions.
    pub updates: bool,
    /// Install them without being asked.
    pub auto_update: bool,
    /// How long a trial without Explorer lasts.
    pub alone_minutes: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub theme: Theme,
    pub glass: Glass,
    /// 0.3 (clear) – 0.95 (nearly solid).
    pub tint: f32,
    /// Strength of the shadow under the glass: 0 (none) – 1.5.
    pub shadow: f32,
    /// Strength of the bright line around the glass: 0 (none) – 1.5.
    pub rim: f32,
    /// Light on the upper edge of the glass: 0 (none) – 1.
    pub gloss: f32,
    /// How far glass made of the wallpaper bends it at its edges: 0 (not at all) – 1.
    pub refraction: f32,
    /// `#rrggbb`; empty follows the wallpaper.
    pub accent: String,
    pub font: String,
    pub style: MotionStyle,
    pub speed: MotionSpeed,
    pub marquee: bool,
    pub album_colour: bool,
}

/// Islands of other versions are skipped, so that one of them does not cost the whole order.
fn known<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Island>, D::Error> {
    let all = Vec::<toml::Value>::deserialize(d)?;
    Ok(all.into_iter().filter_map(|v| v.try_into().ok()).collect())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Bar {
    pub edge: Edge,
    /// The pill hangs from the upper edge of the screen and opens when pointed at.
    pub notch: bool,
    /// The notch is made of the same glass as the rest, not black.
    pub notch_glass: bool,
    /// Everything but the notch is black instead of glass.
    pub black: bool,
    #[serde(deserialize_with = "known")]
    pub order: Vec<Island>,
    pub all_screens: bool,
    /// Only with a bar on every screen.
    pub apps_on: AppsOn,
    /// Open panels beside the bar without moving its islands.
    pub floating_panels: bool,
    pub hide: Hide,
    /// Only while the bar never hides.
    pub reserve_space: bool,
    /// App icon size in device-independent pixels.
    pub icon_size: f32,
    pub start: StartMark,
    pub magnify: bool,
    pub middle_click_closes: bool,
    pub labels: bool,
    pub disk: DiskShows,
    /// App ids. `None` until the first change: then the taskbar's own pins are used.
    pub pins: Option<Vec<String>>,
    pub hidden_apps: Vec<String>,
    pub icons: BTreeMap<String, String>,
    pub start_pins: Option<Vec<String>>,
    /// A button next to Start that opens the user's own folder.
    pub folder: bool,
    /// What is in it: app ids and paths. The files themselves stay where they are.
    pub folder_items: Vec<String>,
    /// Persistent notification icon identities, in the order they were pinned.
    pub tray_pins: Vec<String>,
}

impl Bar {
    pub fn toggle_tray_pin(&mut self, key: &str) {
        if self.tray_pins.iter().any(|k| k == key) {
            self.tray_pins.retain(|k| k != key);
        } else {
            self.tray_pins.push(key.to_owned());
            if !self.order.contains(&Island::Tray) {
                let at = self.order.iter().position(|i| *i == Island::Status).unwrap_or(0);
                self.order.insert(at, Island::Tray);
            }
        }
    }
}

impl Bar {
    /// With the bar itself at the top there is no room for a notch.
    pub fn has_notch(&self) -> bool {
        self.notch && self.edge == Edge::Bottom
    }
    /// Put something in the folder, or take it out again.
    pub fn in_folder(&mut self, item: &str, on: bool) {
        // Windows does not tell paths apart by their case.
        let same = |k: &String| k.to_lowercase() == item.to_lowercase();
        if !on {
            self.folder_items.retain(|k| !same(k));
        } else if !self.folder_items.iter().any(same) {
            self.folder_items.push(item.to_owned());
        }
    }
    /// Among `icons`: the picture chosen for the Start button.
    pub const START: &str = "start:";
    pub const ICON_SIZE_MIN: f32 = 16.0;
    pub const ICON_SIZE_MAX: f32 = 32.0;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Home {
    pub media: bool,
    pub timer: bool,
    pub stash: bool,
    pub todo: bool,
    pub notifications: bool,
    pub calendar: bool,
    pub focus_minutes: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeatherCfg {
    pub town: Option<Town>,
    pub units: Units,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchCfg {
    pub engine: Engine,
    pub files: bool,
    pub recent: bool,
    /// Every app below the pins in Start; without it the search still finds them.
    pub all_apps: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Alerts {
    pub do_not_disturb: bool,
    pub in_pill: bool,
    pub codes: bool,
    pub seconds: u32,
    /// Screenshots wait in the pill for a moment, to be dragged somewhere.
    pub shots: bool,
    pub muted: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Games {
    pub step_aside: bool,
    pub exes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Feeds {
    pub calendars: Vec<String>,
    pub clipboard: bool,
    /// The number of the user's own application at Discord, for the names in a call.
    pub discord: String,
}

impl Default for General {
    fn default() -> Self {
        Self {
            language: crate::i18n::AUTO.into(),
            name: String::new(),
            size: Size::Normal,
            replace_taskbar: true,
            win_key: true,
            alt_tab: true,
            media_keys: true,
            clips_key: true,
            shot_key: true,
            record_sound: true,
            clock: Clock::Auto,
            week_starts_monday: true,
            welcomed: false,
            files: true,
            player: true,
            updates: true,
            auto_update: true,
            alone_minutes: 15,
        }
    }
}
/// The sliders of the glass, all at once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Finish {
    pub tint: f32,
    pub shadow: f32,
    pub rim: f32,
    pub gloss: f32,
    pub refraction: f32,
}
impl Finish {
    pub const CLEAR: Finish = Finish { tint: 0.3, shadow: 0.4, rim: 0.6, gloss: 0.0, refraction: 0.5 };
    pub const GLOSSY: Finish = Finish { tint: 0.32, shadow: 0.8, rim: 1.35, gloss: 0.7, refraction: 1.0 };
    pub const MATTE: Finish = Finish { tint: 0.8, shadow: 0.5, rim: 0.3, gloss: 0.0, refraction: 0.0 };
}
impl Look {
    pub fn finish(&self) -> Finish {
        Finish { tint: self.tint, shadow: self.shadow, rim: self.rim, gloss: self.gloss, refraction: self.refraction }
    }
    pub fn set_finish(&mut self, f: Finish) {
        (self.tint, self.shadow, self.rim, self.gloss, self.refraction) = (f.tint, f.shadow, f.rim, f.gloss, f.refraction);
    }
}
impl Default for Look {
    fn default() -> Self {
        Self {
            theme: Theme::Auto,
            glass: Glass::Live,
            tint: 0.32,
            shadow: 1.0,
            rim: 1.0,
            gloss: 0.0,
            refraction: 0.5,
            accent: String::new(),
            font: String::new(),
            style: MotionStyle::Springy,
            speed: MotionSpeed::Normal,
            marquee: true,
            album_colour: true,
        }
    }
}
impl Default for Bar {
    fn default() -> Self {
        use Island::*;
        Self {
            edge: Edge::Bottom,
            notch: true,
            notch_glass: false,
            black: false,
            order: vec![Disk, Memory, Cpu, Status, Pill, Apps],
            all_screens: true,
            apps_on: AppsOn::Everywhere,
            floating_panels: false,
            hide: Hide::Never,
            reserve_space: true,
            icon_size: 26.0,
            start: StartMark::Drop,
            magnify: true,
            middle_click_closes: false,
            labels: true,
            disk: DiskShows::Free,
            pins: None,
            hidden_apps: vec![],
            icons: BTreeMap::new(),
            start_pins: None,
            folder: false,
            folder_items: vec![],
            tray_pins: vec![],
        }
    }
}
impl Default for Home {
    fn default() -> Self {
        Self { media: true, timer: true, stash: true, todo: true, notifications: true, calendar: true, focus_minutes: 25 }
    }
}
impl Default for WeatherCfg {
    fn default() -> Self {
        Self { town: None, units: Units::Celsius }
    }
}
impl Default for SearchCfg {
    fn default() -> Self {
        Self { engine: Engine::Google, files: true, recent: true, all_apps: true }
    }
}
impl Default for Alerts {
    fn default() -> Self {
        Self { do_not_disturb: false, in_pill: true, codes: true, seconds: 6, shots: true, muted: vec![] }
    }
}
impl Default for Games {
    fn default() -> Self {
        Self { step_aside: true, exes: vec![] }
    }
}
impl Default for Feeds {
    fn default() -> Self {
        Self { calendars: vec![], clipboard: true, discord: String::new() }
    }
}

impl Config {
    /// One bad value must not throw away the whole file, so each section is read on its own.
    pub fn parse(text: &str) -> Config {
        let Ok(t) = text.parse::<toml::Table>() else { return Config::default() };
        fn section<T: for<'a> Deserialize<'a> + Default + Serialize>(t: &toml::Table, k: &str) -> T {
            let Some(v) = t.get(k) else { return T::default() };
            if let Ok(x) = v.clone().try_into() {
                return x;
            }
            // Drop the keys that do not parse, keep the rest.
            let mut good = toml::Table::new();
            for (key, val) in v.as_table().into_iter().flatten() {
                let mut one = toml::Table::new();
                one.insert(key.clone(), val.clone());
                if toml::Value::Table(one).try_into::<T>().is_ok() {
                    good.insert(key.clone(), val.clone());
                }
            }
            toml::Value::Table(good).try_into().unwrap_or_default()
        }
        let mut c = Config {
            general: section(&t, "general"),
            look: section(&t, "look"),
            bar: section(&t, "bar"),
            home: section(&t, "home"),
            weather: section(&t, "weather"),
            search: section(&t, "search"),
            alerts: section(&t, "alerts"),
            games: section(&t, "games"),
            feeds: section(&t, "feeds"),
        };
        c.repair();
        c
    }
    /// Does anything need the notifications of other programs? If not, nobody reads them.
    pub fn reads_notifications(&self) -> bool {
        self.home.notifications || self.alerts.in_pill || self.alerts.codes
    }
    pub fn repair(&mut self) {
        // A language this version does not have, from a newer one or a typo, follows the system.
        if crate::i18n::find(&self.general.language).is_none() {
            self.general.language = crate::i18n::AUTO.into();
        }
        let mut seen = std::collections::HashSet::new();
        self.bar.order.retain(|i| seen.insert(*i));
        for (must, at) in [(Island::Pill, self.bar.order.len() / 2), (Island::Status, 0), (Island::Apps, usize::MAX)] {
            if !self.bar.order.contains(&must) {
                self.bar.order.insert(at.min(self.bar.order.len()), must);
            }
        }
        self.look.tint = if self.look.tint.is_finite() { self.look.tint.clamp(0.3, 0.95) } else { 0.32 };
        let within = |v: f32, max: f32, usual: f32| if v.is_finite() { v.clamp(0.0, max) } else { usual };
        self.look.shadow = within(self.look.shadow, 1.5, 1.0);
        self.look.rim = within(self.look.rim, 1.5, 1.0);
        self.look.gloss = within(self.look.gloss, 1.0, 0.0);
        self.look.refraction = within(self.look.refraction, 1.0, 0.5);
        self.bar.icon_size = if self.bar.icon_size.is_finite() { self.bar.icon_size.clamp(Bar::ICON_SIZE_MIN, Bar::ICON_SIZE_MAX).round() } else { 26.0 };
        if !matches!(self.look.accent.as_str(), "" | "windows") && Color::parse(&self.look.accent).is_none() {
            self.look.accent.clear();
        }
        self.alerts.seconds = self.alerts.seconds.clamp(2, 60);
        self.general.alone_minutes = self.general.alone_minutes.clamp(1, 60);
        self.home.focus_minutes = self.home.focus_minutes.clamp(1, 240);
    }
    pub fn load(path: &Path) -> Config {
        let Some(t) = crate::store::read(path) else { return Config::default() };
        if t.parse::<toml::Table>().is_err() {
            // A slip made by hand would otherwise be lost for good with the next change.
            let _ = std::fs::copy(path, path.with_extension("broken.toml"));
        }
        Config::parse(&t)
    }
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string_pretty(self).map_err(std::io::Error::other)?;
        crate::store::write_atomic(path, text.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn middle_click_keeps_the_old_default_and_remembers_the_choice() {
        let mut c = Config::parse("[bar]\nmagnify = false\nstart = \"windows\"");
        assert_eq!(c.bar.start, StartMark::Windows);
        assert!(!c.bar.middle_click_closes);
        c.bar.middle_click_closes = true;
        let saved = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert!(saved.bar.middle_click_closes);
        assert!(!saved.bar.magnify);
    }

    #[test]
    fn the_folder_keeps_each_thing_once() {
        let mut c = Config::default();
        assert!(!c.bar.folder);
        c.bar.folder = true;
        for i in ["notepad", r"C:\a.txt", r"c:\A.TXT"] {
            c.bar.in_folder(i, true);
        }
        let mut c = Config::parse(&toml::to_string_pretty(&c).unwrap());
        assert!(c.bar.folder);
        assert_eq!(c.bar.folder_items, ["notepad", r"C:\a.txt"]);
        c.bar.in_folder(r"C:\A.txt", false);
        assert_eq!(c.bar.folder_items, ["notepad"]);
    }

    #[test]
    fn round_trip() {
        let mut c = Config::default();
        c.bar.icons.insert("app".into(), "C:\\x.png".into());
        c.weather.town = Some(Town { name: "Łódź".into(), region: "PL".into(), lat: 51.7, lon: 19.4 });
        c.bar.pins = Some(vec!["a".into()]);
        assert!(!Config::parse("[bar]\nall_screens = false").bar.floating_panels);
        c.bar.floating_panels = true;
        assert!(!c.bar.order.contains(&Island::ShowDesktop));
        c.bar.order.push(Island::ShowDesktop);
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
    }

    #[test]
    fn tray_pins_keep_their_order_and_their_place_on_the_bar() {
        let mut c = Config::parse("[bar]\norder = [\"status\", \"pill\", \"apps\"]");
        assert!(c.bar.tray_pins.is_empty() && !c.bar.order.contains(&Island::Tray));
        c.bar.toggle_tray_pin("app:chat:1");
        c.bar.toggle_tray_pin("guid:2222");
        assert_eq!(c.bar.tray_pins, ["app:chat:1", "guid:2222"]);
        assert!(c.bar.order.windows(2).any(|pair| pair == [Island::Tray, Island::Status]));
        assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
        c.bar.toggle_tray_pin("app:chat:1");
        assert_eq!(c.bar.tray_pins, ["guid:2222"]);
        c.bar.order.rotate_left(1);
        c.bar.toggle_tray_pin("guid:2222");
        c.bar.toggle_tray_pin("app:chat:1");
        assert_eq!(c.bar.order.last(), Some(&Island::Tray));
        assert_eq!(c.bar.order.iter().filter(|i| **i == Island::Tray).count(), 1);
    }
    #[test]
    fn languages_round_trip() {
        for lang in ["auto", "en", "pl", "ru"] {
            let c = Config::parse(&format!("[general]\nlanguage = \"{lang}\"\n"));
            assert_eq!(Config::parse(&toml::to_string_pretty(&c).unwrap()), c);
            assert_eq!(c.general.language, lang);
        }
        assert_eq!(Config::parse("[general]\nlanguage = \"unknown\"\n").general.language, "auto");
    }
    #[test]
    fn one_bad_value_costs_one_value() {
        let c = Config::parse("[look]\ntint = \"lots\"\nglass = \"solid\"\n[general]\nname = \"Ola\"\nsize = \"gigantic\"\n[bar]\norder = [\"cpu\", \"cpu\"]\n");
        assert_eq!((c.look.glass, c.look.tint, c.general.name.as_str(), c.general.size), (Glass::Solid, 0.32, "Ola", Size::Normal));
        for must in [Island::Pill, Island::Apps, Island::Status] {
            assert_eq!(c.bar.order.iter().filter(|i| **i == must).count(), 1);
        }
        assert_eq!(Config::parse("not toml ["), Config::default());
    }
    #[test]
    fn settings_of_removed_features_still_load() {
        let c = Config::parse("[bar]\norder = [\"github\", \"cpu\", \"ai\", \"apps\"]\n[ai]\nt3 = true\n[alerts]\nagents = \"all\"\nseconds = 9\n[feeds]\ngithub = \"ada\"\n");
        assert_eq!(c.bar.order, [Island::Status, Island::Cpu, Island::Pill, Island::Apps]);
        assert_eq!(c.alerts.seconds, 9);
    }
    #[test]
    fn a_broken_file_is_kept() {
        let p = std::env::temp_dir().join(format!("smooth-{}.toml", std::process::id()));
        std::fs::write(&p, "[look\ntint = 0.5").unwrap();
        assert_eq!(Config::load(&p), Config::default());
        let copy = p.with_extension("broken.toml");
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), "[look\ntint = 0.5");
        let _ = (std::fs::remove_file(p), std::fs::remove_file(copy));
    }
    #[test]
    fn a_finish_survives_the_file() {
        for f in [Finish::CLEAR, Finish::GLOSSY, Finish::MATTE] {
            let mut c = Config::default();
            c.look.set_finish(f);
            // Otherwise the settings would no longer show it as chosen.
            assert_eq!(Config::parse(&toml::to_string(&c).unwrap()).look.finish(), f);
        }
    }
    #[test]
    fn values_are_clamped() {
        let c = Config::parse("[look]\ntint = 9.0\naccent = \"red\"\n[alerts]\nseconds = 0\n[general]\nalone_minutes = 600\n");
        assert_eq!((c.look.tint, c.look.accent.as_str(), c.alerts.seconds, c.general.alone_minutes), (0.95, "", 2, 60));
        assert_eq!(c.look.shadow, 1.0);
        assert_eq!(Config::parse("[look]\nshadow = 9.0\n").look.shadow, 1.5);
        assert_eq!(Config::parse("[look]\nshadow = -1.0\n").look.shadow, 0.0);
        let l = Config::parse("[look]\nrim = 9.0\ngloss = nan\nrefraction = -2.0\n[bar]\nstart = \"dots\"\n");
        assert_eq!((l.look.rim, l.look.gloss, l.look.refraction, l.bar.start), (1.5, 0.0, 0.0, StartMark::Dots));
        assert_eq!(Config::parse("[look]\naccent = \"windows\"\n").look.accent, "windows");
    }
}
