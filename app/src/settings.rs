//! Persisted user settings: language, theme, the download choices and the destinations, in `settings.json` under the
//! OS app-data folder.
//!
//! The folder mirrors the electron convention exactly: `…\AppData\Roaming\yaiol\<Product Name>`,
//! with a ` (Dev)` suffix on a debug build so a dev run and an installed copy never share state.
//! The file name is plain (`settings.json`) — the folder is already per-app, so there is no
//! storage-prefix to namespace it.

use engine::area::Density;
use engine::destination::{self, Destination};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub lang: String,
    pub theme: String,
    /// What a download does: size, format, tags, waits. Where it goes is the destination's.
    pub options: engine::job::Options,
    /// The destinations and the picked one; their fields sit beside the others in the file.
    #[serde(flatten)]
    pub places: Places,
    /// How thick the area search is, as last chosen.
    pub search: SearchDensity,
}

/// Where downloads go: the destinations in the order the user keeps them, and the one picked in the panel.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Places {
    pub destinations: Vec<Destination>,
    /// An id of `destinations`, or of the one-off folder.
    pub destination_id: String,
    /// A folder picked with "Pick Destination…": used for this run only, never added to `destinations` (so it is not saved).
    #[serde(skip)]
    pub picked: Option<Destination>,
}

/// The id of the one-off folder.
const PICKED_ID: &str = "picked-once";

impl Default for Places {
    fn default() -> Self {
        let first = Destination::seeded();
        Self { destination_id: first.id.clone(), destinations: vec![first], picked: None }
    }
}

impl Places {
    /// The destination picked, or the first one when the saved id is no longer in the list.
    pub fn current(&self) -> Destination {
        self.picked
            .iter()
            .chain(&self.destinations)
            .find(|d| d.id == self.destination_id)
            .or_else(|| self.destinations.first())
            .cloned()
            .unwrap_or_else(Destination::seeded)
    }

    /// The download choices with the picked destination's folder and names put in: what a download is started with.
    pub fn apply(&self, mut options: engine::job::Options) -> engine::job::Options {
        let d = self.current();
        options.dir = folder_of(&d).display().to_string();
        options.pattern = d.pattern;
        options.city_folder = d.city_folder;
        options
    }

    /// Use `dir` for the downloads without saving a destination for it: a saved one that already writes there is
    /// chosen, else a one-off that names its files as the destination picked until now does.
    pub fn pick_folder_once(&mut self, dir: &Path) {
        if let Some(d) = self.destinations.iter().find(|d| d.writes_to(dir)) {
            self.destination_id = d.id.clone();
            return;
        }
        let now = self.current();
        let one = Destination { id: PICKED_ID.to_owned(), pattern: now.pattern, city_folder: now.city_folder, ..Destination::for_folder(dir) };
        self.destination_id = one.id.clone();
        self.picked = Some(one);
    }

    /// Takes a destination off the list (never the last one) and says which is first now.
    pub fn delete(&mut self, id: &str) -> String {
        if self.destinations.len() > 1 {
            self.destinations.retain(|d| d.id != id);
        }
        let first = self.destinations[0].id.clone();
        if self.destination_id == id {
            self.destination_id = first.clone();
        }
        first
    }
}

/// The folder a destination writes into: the one it names, else the app's own folder in the user's pictures, so
/// nothing lands loose.
pub fn folder_of(destination: &Destination) -> PathBuf {
    let own = dirs::picture_dir().or_else(dirs::home_dir).unwrap_or_default().join(crate::APP_NAME);
    let chosen = destination.folder.trim();
    if chosen.is_empty() {
        own
    } else if Path::new(chosen).is_absolute() {
        PathBuf::from(chosen)
    } else {
        own.join(chosen)
    }
}

/// The Search view's density choice.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchDensity {
    pub density: Density,
    /// "Custom": the distance between search points is typed, in place of a density.
    pub custom: bool,
    /// That distance, in metres.
    pub distance_m: f64,
}

impl Default for SearchDensity {
    fn default() -> Self {
        Self { density: Density::Medium, custom: false, distance_m: 20.0 }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self { lang: "en".to_owned(), theme: "light".to_owned(), options: engine::job::Options::default(), places: Places::default(), search: SearchDensity::default() }
    }
}

/// The app's own folder under the OS app-data folder.
pub fn folder() -> Option<PathBuf> {
    let folder = if cfg!(debug_assertions) {
        format!("{} (Dev)", crate::APP_NAME)
    } else {
        crate::APP_NAME.to_owned()
    };
    Some(dirs::data_dir()?.join("yaiol").join(folder))
}

fn path() -> Option<PathBuf> {
    Some(folder()?.join("settings.json"))
}

pub fn load() -> Settings {
    path().map(|p| load_from(&p)).unwrap_or_default()
}

pub fn save(settings: &Settings) {
    if let Some(p) = path() {
        save_to(&p, settings);
    }
}

fn load_from(path: &Path) -> Settings {
    fs::read_to_string(path).ok().and_then(|text| parse(&text)).unwrap_or_default()
}

/// The settings a settings file holds, brought up to date; `None` when it is not one (an import then changes nothing).
pub fn parse(text: &str) -> Option<Settings> {
    let value: serde_json::Value = serde_json::from_str(text).ok().filter(serde_json::Value::is_object)?;
    let mut settings: Settings = serde_json::from_value(value.clone()).ok()?;
    // A file from before destinations held ONE folder and ONE file name: they become the first destination.
    if value.get("destinations").is_none() {
        let old = |key: &str| value.get("options").and_then(|o| o.get(key)).and_then(|v| v.as_str()).unwrap_or("").trim().to_owned();
        let (dir, pattern) = (old("dir"), old("pattern"));
        let own = folder_of(&Destination::seeded());
        let mut first = if dir.is_empty() || Path::new(&dir) == own { Destination::seeded() } else { Destination::for_folder(Path::new(&dir)) };
        if !pattern.is_empty() {
            first.pattern = pattern;
        }
        settings.places = Places { destination_id: first.id.clone(), destinations: vec![first], picked: None };
    }
    settings.places.destinations = destination::repaired(std::mem::take(&mut settings.places.destinations));
    Some(settings)
}

fn save_to(path: &Path, settings: &Settings) {
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(settings) {
        let _ = fs::write(path, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("yaiol-settings-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn round_trips() {
        let p = temp("roundtrip").join("settings.json");
        let mut s = Settings { lang: "ar".to_owned(), theme: "dark".to_owned(), ..Settings::default() };
        s.options.zoom = 3;
        s.options.pano_delay.to = 4.5;
        let mut trips = Destination::new("Trips", "C:/trips");
        trips.city_folder = true;
        s.places = Places { destination_id: trips.id.clone(), destinations: vec![Destination::seeded(), trips], picked: None };
        s.search = SearchDensity { density: Density::Low, custom: true, distance_m: 35.0 };
        save_to(&p, &s);
        assert!(load_from(&p) == s);
        let _ = fs::remove_dir_all(p.parent().unwrap());
    }

    #[test]
    fn missing_or_broken_file_gives_defaults() {
        assert!(load_from(&temp("missing")) == Settings::default());
        let p = temp("broken");
        fs::write(&p, "{ not json").unwrap();
        assert!(load_from(&p) == Settings::default());
        let _ = fs::remove_file(p);
    }

    #[test]
    fn a_partial_file_keeps_the_rest_at_defaults() {
        let p = temp("partial");
        fs::write(&p, r#"{ "theme": "dark" }"#).unwrap();
        let s = load_from(&p);
        assert_eq!((s.lang.as_str(), s.theme.as_str()), ("en", "dark"));
        assert!(s.options == engine::job::Options::default());
        assert!(s.search == SearchDensity::default());
        assert!(s.places == Places::default());
        let _ = fs::remove_file(p);
    }

    #[test]
    fn the_folder_and_name_of_an_older_file_become_the_first_destination() {
        let s = parse(r#"{ "options": { "dir": "C:/old/panoramas", "pattern": "%year%-%p%", "zoom": 3 } }"#).unwrap();
        let d = s.places.current();
        assert_eq!((d.name.as_str(), d.folder.as_str(), d.pattern.as_str(), d.city_folder), ("panoramas", "C:/old/panoramas", "%year%-%p%", false));
        assert_eq!((s.places.destinations.len(), s.options.zoom), (1, 3));
        // The app's own folder is the seeded destination, not one of its own.
        let own = folder_of(&Destination::seeded()).display().to_string();
        let text = serde_json::json!({ "options": { "dir": own, "pattern": "%i%" } }).to_string();
        let d = parse(&text).unwrap().places.current();
        assert_eq!((d.id.as_str(), d.folder.as_str(), d.pattern.as_str()), ("default-pictures", "", "%i%"));
    }

    #[test]
    fn a_download_takes_its_folder_and_name_from_the_picked_destination() {
        let mut places = Places::default();
        places.destinations[0].city_folder = true;
        let o = places.apply(engine::job::Options::default());
        assert!(Path::new(&o.dir).ends_with(crate::APP_NAME) && o.city_folder);
        assert_eq!(o.pattern, "%p%");
        // A one-off folder keeps the way the files were named.
        places.pick_folder_once(Path::new("C:/elsewhere"));
        let o = places.apply(engine::job::Options::default());
        assert_eq!((o.dir.as_str(), o.city_folder, places.destinations.len()), ("C:/elsewhere", true, 1));
        // The last destination stays, and a deleted pick falls back to the first.
        let first = places.delete("default-pictures");
        assert_eq!((first.as_str(), places.destinations.len()), ("default-pictures", 1));
        places.destination_id = "gone".to_owned();
        assert_eq!(places.current().id, "default-pictures");
    }
}
