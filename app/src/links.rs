//! The list of links and IDs, kept from one session to the next.
//!
//! `links.json`, beside `settings.json`: every row, in order, rewritten each time the list changes. A row is saved with
//! what is known about its panorama (so it is not asked again) and, once downloaded, with the file it became.

use crate::list::{Entry, Look};
use engine::job::Saved;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct KeptFile {
    path: PathBuf,
    width: u32,
    height: u32,
    bytes: u64,
    lat: f64,
    lng: f64,
    date: Option<(i32, u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    line: String,
    pano_id: Option<String>,
    at: Option<(f64, f64)>,
    date: Option<String>,
    thumb: Option<String>,
    /// The lookup answered. False = the row is looked up again at the next start.
    looked: bool,
    /// The file the download made, when it finished.
    done: Option<KeptFile>,
}

fn keep(row: &Entry) -> Kept {
    Kept {
        line: row.line.clone(),
        pano_id: row.pano_id.clone(),
        at: row.at,
        date: row.date.clone(),
        thumb: row.thumb.clone(),
        looked: row.look == Look::Done,
        done: row.saved().map(|s| KeptFile { path: s.path.clone(), width: s.width, height: s.height, bytes: s.bytes, lat: s.lat, lng: s.lng, date: s.date }),
    }
}

/// A finished row whose file is gone comes back as one to download.
fn restore(id: u64, k: Kept) -> Entry {
    let saved = k.done.filter(|f| f.path.is_file()).map(|f| Saved { path: f.path, width: f.width, height: f.height, bytes: f.bytes, lat: f.lat, lng: f.lng, date: f.date });
    let look = if k.looked { Look::Done } else { Look::Queued };
    Entry { id, line: k.line, pano_id: k.pano_id, at: k.at, date: k.date, thumb: k.thumb, look, result: saved.map(Ok) }
}

fn path() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("links.json"))
}

/// The saved list, its rows numbered from 0.
pub fn load() -> Vec<Entry> {
    path().map(|p| load_from(&p)).unwrap_or_default()
}

pub fn save(rows: &[Entry]) {
    if let Some(p) = path() {
        save_to(&p, rows);
    }
}

/// The rows as an export holds them: what `links.json` holds.
pub fn to_value(rows: &[Entry]) -> Option<serde_json::Value> {
    serde_json::to_value(rows.iter().map(keep).collect::<Vec<_>>()).ok()
}

/// The rows an export brings, numbered from 0; `None` when they cannot be read.
pub fn from_value(value: &serde_json::Value) -> Option<Vec<Entry>> {
    let kept: Vec<Kept> = serde_json::from_value(value.clone()).ok()?;
    Some(numbered(kept))
}

fn numbered(kept: Vec<Kept>) -> Vec<Entry> {
    (0..).zip(kept.into_iter().filter(|k| !k.line.is_empty())).map(|(id, k)| restore(id, k)).collect()
}

/// A file that is missing or cannot be read is an empty list, never an error.
fn load_from(path: &Path) -> Vec<Entry> {
    let Ok(text) = fs::read_to_string(path) else { return Vec::new() };
    let kept: Vec<Kept> = serde_json::from_str(&text).unwrap_or_default();
    numbered(kept)
}

/// An unchanged list is not written again.
fn save_to(path: &Path, rows: &[Entry]) {
    let kept: Vec<Kept> = rows.iter().map(keep).collect();
    let Ok(text) = serde_json::to_string_pretty(&kept) else { return };
    if fs::read_to_string(path).is_ok_and(|old| old == text) {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(path, text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use engine::error::{ErrKind, PanoError};

    fn row(id: u64, line: &str) -> Entry {
        Entry { id, line: line.to_owned(), pano_id: None, at: None, date: None, thumb: None, look: Look::Queued, result: None }
    }

    #[test]
    fn the_list_comes_back_as_it_was_saved() {
        let dir = std::env::temp_dir().join(format!("pnrd-links-{}", std::process::id()));
        let file = dir.join("links.json");
        let picture = dir.join("two.jpg");
        let saved = |path: PathBuf| Saved { path, width: 8, height: 4, bytes: 9, lat: 1.5, lng: 2.5, date: Some((2019, 4, 6)) };

        let waiting = row(0, "one");
        let mut done = row(1, "two");
        (done.pano_id, done.at, done.date, done.thumb) = (Some("two".into()), Some((1.5, 2.5)), Some("2019-04-06".into()), Some("data:x".into()));
        done.look = Look::Done;
        done.result = Some(Ok(saved(picture.clone())));
        let mut gone = row(2, "three");
        gone.look = Look::Done;
        gone.result = Some(Ok(saved(dir.join("missing.jpg"))));
        let mut failed = row(3, "four");
        failed.look = Look::Failed(PanoError::new(ErrKind::Network, ""));

        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&picture, b"x").unwrap();
        save_to(&file, &[waiting.clone(), done.clone(), gone.clone(), failed.clone()]);
        let back = load_from(&file);
        assert_eq!(back[..2], [waiting, done]);
        assert_eq!(back[2].result, None, "the file is gone: the row is to be downloaded again");
        assert_eq!(back[3].look, Look::Queued, "a failed lookup is asked again");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_missing_or_broken_file_is_an_empty_list() {
        let dir = std::env::temp_dir().join(format!("pnrd-links-bad-{}", std::process::id()));
        let file = dir.join("links.json");
        assert!(load_from(&file).is_empty());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, "not json").unwrap();
        assert!(load_from(&file).is_empty());
        std::fs::write(&file, r#"[{"line":""},{"line":"one","unknown":1}]"#).unwrap();
        assert_eq!(load_from(&file).len(), 1, "a row without a line is dropped, an unknown field is ignored");
        let _ = fs::remove_dir_all(dir);
    }
}
