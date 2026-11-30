//! The town a place is in, asked of Photon (komoot's free reverse search over OpenStreetMap data, no key): what
//! the sub-folder per city is named after. It is a shared free server, so it is asked once a second at the most.

use crate::error::{ErrKind, PanoError};
use crate::net::{self, Net};
use serde_json::Value;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

const REVERSE: &str = "https://photon.komoot.io/reverse";

/// The least time between two questions to the server.
const PAUSE: Duration = Duration::from_secs(1);

/// When the server was last asked, by any download.
static ASKED: Mutex<Option<Instant>> = Mutex::new(None);

fn url(lat: f64, lng: f64) -> String {
    format!("{REVERSE}?lat={lat:.6}&lon={lng:.6}")
}

/// The folder name of the town at a place; `None` where there is none (the sea, open country with no town to name).
/// A question that fails is an error, never a `None`: a picture must not land in the wrong folder without a word.
pub fn folder_at(lat: f64, lng: f64, net: &Net, abort: &AtomicBool) -> Result<Option<String>, PanoError> {
    let wait = ASKED.lock().unwrap().map_or(Duration::ZERO, |at| PAUSE.saturating_sub(at.elapsed()));
    if net::sleep(wait, abort) {
        return Err(PanoError::aborted());
    }
    *ASKED.lock().unwrap() = Some(Instant::now());
    let failed = |e: PanoError| if e.kind == ErrKind::Aborted { e } else { PanoError::new(ErrKind::City, e.detail) };
    let body = net.get_text(&url(lat, lng), abort).map_err(failed)?;
    Ok(town(&body)?.and_then(|name| folder_name(&name)))
}

/// The town of Photon's answer: the town of the nearest thing it knows, or that thing's own name when it is a town.
/// Names come as the place writes them (München, 東京都).
fn town(body: &str) -> Result<Option<String>, PanoError> {
    let unreadable = || PanoError::new(ErrKind::City, "the answer could not be read");
    let answer: Value = serde_json::from_str(body).map_err(|_| unreadable())?;
    let features = answer.get("features").and_then(Value::as_array).ok_or_else(unreadable)?;
    let Some(place) = features.first().and_then(|f| f.get("properties")) else { return Ok(None) };
    let text = |key: &str| place.get(key).and_then(Value::as_str);
    let own = text("name").filter(|_| text("type") == Some("city"));
    Ok(text("city").or(own).map(str::to_owned))
}

/// A town's name as a folder's: the characters a file system refuses are replaced; `None` when nothing is left.
pub fn folder_name(town: &str) -> Option<String> {
    let safe: String = town.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c }).collect();
    let short: String = safe.trim_matches(|c: char| c == '.' || c.is_whitespace()).chars().take(100).collect();
    let mut name = short.trim_end_matches(|c: char| c == '.' || c.is_whitespace()).to_owned();
    if name.is_empty() {
        return None;
    }
    // Windows keeps these names for devices, whatever the case.
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    if device {
        name.insert(0, '_');
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_town_is_read_from_the_nearest_thing() {
        let answer = r#"{"type":"FeatureCollection","features":[{"properties":{"type":"street","name":"Marienplatz","district":"Altstadt","city":"München"}}]}"#;
        assert_eq!(town(answer).unwrap().as_deref(), Some("München"));
        let itself = r#"{"features":[{"properties":{"type":"city","name":"Carcassonne"}}]}"#;
        assert_eq!(town(itself).unwrap().as_deref(), Some("Carcassonne"));
    }

    #[test]
    fn no_town_is_none_and_a_broken_answer_is_an_error() {
        assert_eq!(town(r#"{"features":[]}"#).unwrap(), None);
        assert_eq!(town(r#"{"features":[{"properties":{"type":"house","name":"A hut","county":"Vienne"}}]}"#).unwrap(), None);
        assert_eq!(town("<html>busy</html>").unwrap_err().kind, ErrKind::City);
        assert_eq!(town(r#"{"message":"error"}"#).unwrap_err().kind, ErrKind::City);
    }

    #[test]
    fn a_town_is_made_a_safe_folder_name() {
        assert_eq!(folder_name("Biel/Bienne").as_deref(), Some("Biel_Bienne"));
        assert_eq!(folder_name(" St. John's. ").as_deref(), Some("St. John's"));
        assert_eq!(folder_name("Aux").as_deref(), Some("_Aux"));
        assert_eq!(folder_name("Auxerre").as_deref(), Some("Auxerre"));
        assert_eq!(folder_name(" .. "), None);
        assert_eq!(folder_name(&"a".repeat(300)).unwrap().len(), 100);
    }

    /// Asks the real server: `cargo test -p panorama-downloader-engine live_city -- --ignored --nocapture`.
    #[test]
    #[ignore = "asks the real server"]
    fn live_city() {
        let (net, go) = (Net::default(), AtomicBool::new(false));
        assert_eq!(folder_at(43.2065, 2.3637, &net, &go).unwrap().as_deref(), Some("Carcassonne"));
        assert_eq!(folder_at(45.0, -40.0, &net, &go).unwrap(), None);
    }
}
