//! What the service says about one panorama, and the addresses it is asked at.
//!
//! The answer is a positional JSON array behind a junk prefix. Every index below was read off real answers;
//! none is documented, so a missing one is a readable error, never a panic, and `parse` is tested against a
//! saved answer shape.

use crate::error::{ErrKind, PanoError};
use serde_json::Value;

/// A panorama's facts as the service reports them.
#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub pano_id: String,
    /// Size of the full picture at the highest zoom, in pixels.
    pub width: u32,
    pub height: u32,
    /// The highest zoom this panorama has (zoom 0 is the smallest).
    pub max_zoom: u32,
    /// The size (width, height) the service gives for each zoom, from zoom 0 up.
    pub levels: Vec<(u32, u32)>,
    pub lat: f64,
    pub lng: f64,
    /// Degrees clockwise from north that the centre of the picture faces.
    pub heading: f64,
    pub elevation: Option<f64>,
    pub copyright: Option<String>,
    /// Year, month, day (day 0 when the service gives none).
    pub date: Option<(i32, u32, u32)>,
}

/// Tiles are square and this big, at every zoom.
pub const TILE: u32 = 512;

/// Where the facts of a classic panorama are asked.
pub fn meta_url(pano_id: &str) -> String {
    // The service asks the kind of the ID in the request: 2 for a classic panorama, 10 for a reference one (asked as 2 it answers "no such panorama").
    let kind = if crate::ids::kind(pano_id) == Some(crate::ids::Kind::Reference) { 10 } else { 2 };
    format!(
        "https://www.google.com/maps/photometa/v1?authuser=0&hl=en&gl=us&pb=!1m4!1smaps_sv.tactile!11m2!2m1!1b1!2m2!1sen!2sus!3m3!1m2!1e{kind}!2s{pano_id}!4m57!1e1!1e2!1e3!1e4!1e5!1e6!1e8!1e12!2m1!1e1!4m1!1i48!5m1!1e1!5m1!1e2!6m1!1e1!6m1!1e2!9m36!1m3!1e2!2b1!3e2!1m3!1e2!2b0!3e3!1m3!1e3!2b1!3e2!1m3!1e3!2b0!3e3!1m3!1e8!2b0!3e3!1m3!1e1!2b0!3e3!1m3!1e4!2b0!3e3!1m3!1e10!2b1!3e2!1m3!1e10!2b0!3e3"
    )
}

/// Where one tile is fetched.
pub fn tile_url(pano_id: &str, zoom: u32, x: u32, y: u32) -> String {
    format!("https://streetviewpixels-pa.googleapis.com/v1/tile?cb_client=maps_sv.tactile&panoid={pano_id}&zoom={zoom}&x={x}&y={y}")
}

/// True for the answer a service gives when it wants a human: rate limit or a captcha page.
pub fn is_throttle(status: u16, body: &str) -> bool {
    status == 429 || body.contains("captcha-form") || body.contains("websearch/answer/86640")
}

fn at<'a>(v: &'a Value, path: &[usize]) -> Option<&'a Value> {
    path.iter().try_fold(v, |cur, i| cur.get(*i))
}

fn num(v: &Value, path: &[usize]) -> Option<f64> {
    let n = at(v, path)?;
    n.as_f64().or_else(|| n.as_str().and_then(|s| s.parse().ok()))
}

fn bad(detail: impl Into<String>) -> PanoError {
    PanoError::new(ErrKind::Parse, detail)
}

/// The facts in one answer of the metadata address.
pub fn parse(pano_id: &str, body: &str) -> Result<Meta, PanoError> {
    let start = body.find('[').ok_or_else(|| bad("the answer holds no data"))?;
    let end = body.rfind(']').ok_or_else(|| bad("the answer holds no data"))?;
    let root: Value = serde_json::from_str(&body[start..=end]).map_err(|e| bad(format!("the answer is not JSON: {e}")))?;
    let d = at(&root, &[1, 0]).ok_or_else(|| PanoError::new(ErrKind::NoImage, "no panorama with this ID"))?;
    // The first field is a status: 1 for a panorama that exists, 2 for one that does not (or no longer does).
    if num(d, &[0, 0]).is_some_and(|status| status != 1.0) {
        return Err(PanoError::new(ErrKind::NoImage, "no panorama with this ID"));
    }

    let height = num(d, &[2, 2, 0]).ok_or_else(|| bad("no picture size"))? as u32;
    let width = num(d, &[2, 2, 1]).ok_or_else(|| bad("no picture size"))? as u32;
    if width == 0 || height == 0 {
        return Err(bad("the picture size is zero"));
    }
    // One entry per zoom, each `[[height, width]]`; the last is the full picture.
    let levels: Vec<(u32, u32)> = at(d, &[2, 3, 0])
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|l| Some((num(l, &[0, 1])? as u32, num(l, &[0, 0])? as u32))).collect())
        .unwrap_or_default();
    if levels.is_empty() {
        return Err(bad("no zoom levels"));
    }
    let max_zoom = levels.len() as u32 - 1;
    let lat = num(d, &[5, 0, 1, 0, 2]).ok_or_else(|| bad("no latitude"))?;
    let lng = num(d, &[5, 0, 1, 0, 3]).ok_or_else(|| bad("no longitude"))?;
    let facing = num(d, &[5, 0, 1, 2, 0]).unwrap_or(0.0);
    let heading = swap_heading(facing);
    let elevation = num(d, &[5, 0, 1, 1, 0]).filter(|e| e.is_finite());
    // The line with the year first; the bare publisher name when there is no such line. A picture somebody uploaded carries a
    // generic line first ("Images may be subject to copyright") and its author second: the author is the right one.
    let mut places = [&[4, 0, 0, 0, 0][..], &[4, 1, 0, 0, 0][..]];
    if crate::ids::kind(pano_id) == Some(crate::ids::Kind::Reference) {
        places.reverse();
    }
    let copyright = places
        .iter()
        .find_map(|p| at(d, p).and_then(Value::as_str))
        .map(str::to_owned);
    let date = match (num(d, &[6, 7, 0]), num(d, &[6, 7, 1]), num(d, &[6, 7, 2])) {
        (Some(y), Some(m), day) => Some((y as i32, m as u32, day.unwrap_or(0.0) as u32)),
        _ => None,
    };
    Ok(Meta { pano_id: pano_id.to_owned(), width, height, max_zoom, levels, lat, lng, heading, elevation, copyright, date })
}

/// The answer's heading is the compass direction the picture's middle looks at. What the files and `%northdeg%` carry is the
/// north rotation (how far from the picture's left edge north lies), `540 − heading`; the same sum turns it back.
/// Checked against the positions of neighbouring panoramas along a drive (2026-11-26).
pub fn swap_heading(degrees: f64) -> f64 {
    (540.0 - degrees).rem_euclid(360.0)
}

/// The picture's size at `zoom` (clamped to what the panorama has) and the grid of tiles that covers it.
pub fn grid(meta: &Meta, zoom: u32) -> Grid {
    let zoom = zoom.min(meta.max_zoom);
    let (width, height) = meta.levels.get(zoom as usize).copied().unwrap_or((meta.width, meta.height));
    let (width, height) = (width.max(1), height.max(1));
    Grid { zoom, width, height, cols: width.div_ceil(TILE), rows: height.div_ceil(TILE) }
}

/// The tiles of one panorama at one zoom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    pub zoom: u32,
    pub width: u32,
    pub height: u32,
    pub cols: u32,
    pub rows: u32,
}

impl Grid {
    pub fn tiles(&self) -> usize {
        (self.cols * self.rows) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape of a real answer, with the junk prefix, reduced to the positions `parse` reads.
    fn answer() -> String {
        let levels = serde_json::json!([[[[208, 416]], [[416, 832]], [[832, 1664]], [[1664, 3328]], [[3328, 6656]], [[6656, 13312]]], [512, 512]]);
        let d = serde_json::json!([
            [1],
            [2, "My-1UvpeAVsH8LPRYRmXng"],
            [null, null, [6656, 13312], levels],
            null,
            [[[["© 2026 Google"]]], [[["Google"], "//www.google.com/streetview"]]],
            [[null, [[null, null, 40.7165, -73.9834], [12.5], [100.0]]]],
            [null, null, null, null, null, null, null, [2014, 7]]
        ]);
        format!(")]}}'\n{}", serde_json::json!([null, [d]]))
    }

    #[test]
    fn a_real_shaped_answer_parses() {
        let m = parse("My-1UvpeAVsH8LPRYRmXng", &answer()).unwrap();
        assert_eq!((m.width, m.height, m.max_zoom), (13312, 6656, 5));
        assert_eq!(m.levels[0], (416, 208));
        assert_eq!(m.levels[5], (13312, 6656));
        assert!((m.lat - 40.7165).abs() < 1e-9 && (m.lng + 73.9834).abs() < 1e-9);
        assert_eq!(m.heading, 80.0);
        assert_eq!(m.elevation, Some(12.5));
        assert_eq!(m.copyright.as_deref(), Some("© 2026 Google"));
        assert_eq!(m.date, Some((2014, 7, 0)));
    }

    #[test]
    fn a_reference_id_is_asked_as_kind_ten_and_credits_its_author() {
        assert!(meta_url("CIHM0ogKEICAgIDE8f-rCg").contains("!1m2!1e10!2sCIHM0ogKEICAgIDE8f-rCg!"));
        assert!(meta_url("My-1UvpeAVsH8LPRYRmXng").contains("!1m2!1e2!2sMy-1UvpeAVsH8LPRYRmXng!"));
        // Shape of the real answer for such an ID (2026-11-24, a photo sphere on a castle roof), cut to what is read.
        let d = serde_json::json!([
            [1],
            [10, "CIHM0ogKEICAgIDE8f-rCg"],
            [10, 2, [4352, 8704], [[[[136, 272]], [[272, 544]], [[544, 1088]], [[1088, 2176]], [[2176, 4352]], [[4352, 8704]]], [512, 512], 1]],
            null,
            [[[["Images may be subject to copyright.", "en"]]], [[["Ramez-Peter Samaha"], "//maps.google.com/maps/contrib/1"]]],
            [[[1], [[null, null, 47.12469510288809, 0.9969478761904259], null, [17, 90, 0]]]],
            [2, 1, null, null, null, null, null, [2016, 9, 6], [2016, 9, 11, 18]]
        ]);
        let body = format!(")]}}'\n{}", serde_json::json!([[], [d]]));
        let m = parse("CIHM0ogKEICAgIDE8f-rCg", &body).unwrap();
        assert_eq!((m.width, m.height, m.max_zoom), (8704, 4352, 5));
        assert!((m.lat - 47.12469510288809).abs() < 1e-9 && (m.lng - 0.9969478761904259).abs() < 1e-9);
        assert_eq!(m.copyright.as_deref(), Some("Ramez-Peter Samaha"));
        assert_eq!(m.date, Some((2016, 9, 6)));
        assert_eq!(m.elevation, None);
    }

    #[test]
    fn a_panorama_that_no_longer_exists_says_so() {
        // What the service answers for an ID it does not know: status 2, nothing else.
        let e = parse("x", ")]}'\n[[],[[[2],[2,\"x\"],null,null,null,null,null,[]]]]").unwrap_err();
        assert_eq!(e.kind, ErrKind::NoImage);
    }

    #[test]
    fn a_missing_field_is_a_readable_error_not_a_panic() {
        let e = parse("x", ")]}'\n[null,[[null]]]").unwrap_err();
        assert_eq!(e.kind, ErrKind::Parse);
        let e = parse("x", "no data here").unwrap_err();
        assert_eq!(e.kind, ErrKind::Parse);
        let e = parse("x", ")]}'\n[null,null]").unwrap_err();
        assert_eq!(e.kind, ErrKind::NoImage);
    }

    #[test]
    fn the_grid_follows_the_zoom() {
        let m = parse("x", &answer()).unwrap();
        let top = grid(&m, 5);
        assert_eq!((top.width, top.height, top.cols, top.rows, top.tiles()), (13312, 6656, 26, 13, 338));
        let low = grid(&m, 1);
        assert_eq!((low.width, low.height, low.cols, low.rows), (832, 416, 2, 1));
        assert_eq!(grid(&m, 9).zoom, 5, "a zoom the panorama lacks is clamped");
    }

    #[test]
    fn an_odd_size_gets_a_partial_last_tile() {
        let m = parse("x", &answer()).unwrap();
        let g = grid(&m, 4);
        assert_eq!((g.width, g.height, g.cols, g.rows), (6656, 3328, 13, 7));
        let g = grid(&m, 3);
        assert_eq!((g.width, g.height, g.cols, g.rows), (3328, 1664, 7, 4));
    }

    #[test]
    fn throttling_is_recognised_by_status_or_page() {
        assert!(is_throttle(429, ""));
        assert!(is_throttle(200, "<form id=\"captcha-form\">"));
        assert!(!is_throttle(200, "[1]"));
    }
}
