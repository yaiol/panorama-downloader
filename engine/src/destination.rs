//! A destination: where downloads go and how they are named. The user keeps a list of them and picks one.

use crate::city;
use crate::tokens::{self, Fields};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Destination {
    pub id: String,
    pub name: String,
    /// The folder the pictures go in; empty = the app's own folder in the user's pictures.
    pub folder: String,
    /// The file name, from tokens (`tokens::expand`).
    pub pattern: String,
    /// Each picture goes into a sub-folder named after the town it was taken in (`city::folder_at`).
    pub city_folder: bool,
}

impl Default for Destination {
    fn default() -> Self {
        Self { id: String::new(), name: String::new(), folder: String::new(), pattern: tokens::DEFAULT_PATTERN.to_owned(), city_folder: false }
    }
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

pub fn new_id() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{nanos:x}-{:x}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

impl Destination {
    pub fn new(name: &str, folder: &str) -> Self {
        Self { id: new_id(), name: name.to_owned(), folder: folder.to_owned(), ..Self::default() }
    }

    /// A destination for one folder, named after it.
    pub fn for_folder(dir: &Path) -> Self {
        let name = dir.file_name().map_or_else(|| dir.display().to_string(), |n| n.to_string_lossy().into_owned());
        Self::new(&name, &dir.display().to_string())
    }

    /// The one a fresh install holds: the app's own folder.
    pub fn seeded() -> Self {
        Self { id: "default-pictures".to_owned(), name: "Pictures".to_owned(), ..Self::default() }
    }

    /// True when this destination writes straight into `dir`.
    pub fn writes_to(&self, dir: &Path) -> bool {
        !self.folder.trim().is_empty() && Path::new(self.folder.trim()) == dir && !self.city_folder
    }
}

/// A list the app can use: never empty, every entry with an id of its own.
pub fn repaired(mut list: Vec<Destination>) -> Vec<Destination> {
    if list.is_empty() {
        list.push(Destination::seeded());
    }
    let mut seen = std::collections::HashSet::new();
    for d in &mut list {
        if d.id.is_empty() || !seen.insert(d.id.clone()) {
            d.id = new_id();
            seen.insert(d.id.clone());
        }
    }
    list
}

/// What a file would be called under a destination, for the editor: a made-up panorama, in a made-up town.
pub fn example(pattern: &str, city_folder: bool) -> String {
    let sample = Fields { index: 1, pano_id: "RcPiEWb07a5ra53LwnqMfA", lat: 43.2065, lng: 2.3637, elevation: Some(111.0), heading: 90.0, zoom: 5, date: Some((2024, 6, 15)) };
    let file = format!("{}.jpg", tokens::expand(pattern, &sample));
    match city_folder.then(|| city::folder_name("Carcassonne")).flatten() {
        Some(town) => format!("{town}/{file}"),
        None => file,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_never_empty_and_ids_are_their_own() {
        assert_eq!(repaired(Vec::new()), [Destination::seeded()]);
        let twice = vec![Destination::seeded(), Destination::seeded(), Destination::default()];
        let fixed = repaired(twice);
        assert_eq!(fixed[0].id, "default-pictures");
        assert!(fixed[1].id != fixed[0].id && !fixed[2].id.is_empty() && fixed[2].id != fixed[1].id);
    }

    #[test]
    fn a_folder_is_recognised_only_when_written_straight_into() {
        let mut d = Destination::for_folder(Path::new("C:/pictures/Trips"));
        assert_eq!(d.name, "Trips");
        assert!(d.writes_to(Path::new("C:/pictures/Trips")));
        d.city_folder = true;
        assert!(!d.writes_to(Path::new("C:/pictures/Trips")));
        assert!(!Destination::seeded().writes_to(Path::new("")));
    }

    #[test]
    fn the_example_shows_the_town_folder() {
        assert_eq!(example("%year%-%3i%", false), "2024-001.jpg");
        assert_eq!(example("%year%-%3i%", true), "Carcassonne/2024-001.jpg");
    }
}
