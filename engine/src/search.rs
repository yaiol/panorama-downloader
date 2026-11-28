//! Looking for panoramas in an area: one request per grid point, the answers gathered without repeats.
//!
//! The answer is a positional array behind a junk prefix, like the metadata. A row is `[id, …]` with the position
//! in `row[8][0]` as `[3, lng, lat]`; only those two facts are read, so a change elsewhere in the row costs nothing.

use crate::area::{Area, Point};
use crate::error::{ErrKind, PanoError};
use crate::ids::{self, Kind};
use crate::meta;
use crate::net::{self, Net};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// A panorama the search found.
#[derive(Clone, PartialEq, Debug)]
pub struct Found {
    pub pano_id: String,
    /// Where it stands, when the answer says.
    pub at: Option<Point>,
    /// The day it was taken as `YYYY-MM-DD` (`YYYY-MM` when the answer has no day), when the answer says.
    pub date: Option<String>,
    /// The answer's own small picture of it (100 x 80); `bigger_thumb` turns it into the preview's address.
    pub thumb: Option<String>,
    /// For a reference id (a picture somebody uploaded): the address its picture is served at, with no size part.
    pub picture: Option<String>,
    /// Classic ids download by their tiles, reference ids as one picture; the others are shown in the list and left out of "Add to the list".
    pub downloadable: bool,
}

impl Found {
    /// Taken by Google itself (a street-level id, old or new), not uploaded by somebody: the filter "Google only".
    pub fn by_google(&self) -> bool {
        matches!(ids::kind(&self.pano_id), Some(Kind::Classic | Kind::Legacy))
    }

    /// What "Add to the list" puts in the list for it: the id, and for a reference id its picture address after it.
    pub fn line(&self) -> String {
        match &self.picture {
            Some(picture) => ids::reference_line(&self.pano_id, picture),
            None => self.pano_id.clone(),
        }
    }
}

/// A picture address of the answer (`…/<token>=w100-h80-…`) without its size part, or `None` when it is not one that is served as a
/// picture of its own.
pub fn picture_base(thumb: &str) -> Option<String> {
    if !thumb.starts_with(ids::PICTURE_HOST) {
        return None;
    }
    let cut = thumb.rfind('=').filter(|at| *at > ids::PICTURE_HOST.len())?;
    Some(thumb[..cut].to_owned())
}

/// The answer's thumbnail address (100 x 80) asked for at a size that is worth looking at, for the preview. Both forms the
/// service uses are handled; an address of a form not known is kept as it is.
pub fn bigger_thumb(url: &str) -> String {
    url.replace("&w=100&h=80&", "&w=480&h=300&").replace("=w100-h80-", "=w480-h300-")
}

/// A day as the lists write it: `YYYY-MM-DD`; a missing day leaves the month, a missing month the year.
pub fn written_date(year: u64, month: Option<u64>, day: Option<u64>) -> String {
    match (month, day) {
        (None, _) => format!("{year:04}"),
        (Some(month), None) => format!("{year:04}-{month:02}"),
        (Some(month), Some(day)) => format!("{year:04}-{month:02}-{day:02}"),
    }
}

/// `[year, month, day, …]` as text.
fn date_text(d: &Value) -> Option<String> {
    let year = d.get(0)?.as_u64()?;
    Some(written_date(year, d.get(1).and_then(Value::as_u64), d.get(2).and_then(Value::as_u64)))
}

/// What the search asks at one point. `radius_m` is how far around the point it looks.
pub fn search_url(at: Point, radius_m: f64) -> String {
    format!(
        "https://www.google.com/maps/rpc/photo/listentityphotos?hl=en&pb=!1e3!5m15!3m1!2i6400!7m12!1m3!1e2!2b1!3e2!1m3!1e3!2b1!3e2!1m3!1e10!2b1!3e2!9m2!2d{:.6}!3d{:.6}!10d{}",
        at.lng,
        at.lat,
        radius_m.round().max(1.0) as u64
    )
}

/// The panoramas in an answer, in the order it gives them. An answer that is not an array is a `Parse` error;
/// an array with no panorama in it is an empty list (a place with no coverage).
pub fn parse(body: &str) -> Result<Vec<Found>, PanoError> {
    let start = body.find('[').ok_or_else(|| PanoError::new(ErrKind::Parse, "the search answer has no array"))?;
    let root: Value = serde_json::from_str(&body[start..]).map_err(|e| PanoError::new(ErrKind::Parse, format!("the search answer is not JSON: {e}")))?;
    // A place with no coverage is answered `[null, 0, null, "<token>", …]` (seen live 2026-11-23): no list, and not an error.
    if root.get(0).is_some_and(Value::is_null) {
        return Ok(Vec::new());
    }
    let rows = root.get(0).and_then(Value::as_array).ok_or_else(|| PanoError::new(ErrKind::Parse, "the search answer has no list of panoramas"))?;
    let mut out = Vec::new();
    for row in rows {
        let Some(id) = row.get(0).and_then(Value::as_str) else { continue };
        // Every kind of id is kept: the list shows what exists, and only a classic one can be downloaded.
        let Some(kind) = ids::kind(id) else { continue };
        let at = row.get(8).and_then(|v| v.get(0)).and_then(|p| Some(Point { lng: p.get(1)?.as_f64()?, lat: p.get(2)?.as_f64()? }));
        let thumb = row.get(6).and_then(|v| v.get(0)).and_then(Value::as_str).map(str::to_owned);
        let date = row.get(21).and_then(|v| v.get(6)).and_then(|v| v.get(8)).and_then(date_text);
        let picture = if kind == Kind::Reference { thumb.as_deref().and_then(picture_base) } else { None };
        let downloadable = kind == Kind::Classic || picture.is_some();
        out.push(Found { pano_id: id.to_owned(), at, date, thumb, picture, downloadable });
    }
    Ok(out)
}

#[derive(Clone, Debug)]
pub struct SearchOptions {
    /// Distance between two grid points, metres.
    pub step_m: f64,
    /// Keep what stands outside the area (the search looks around each point, so some of it does).
    pub keep_outside: bool,
    /// Random wait before each request, seconds.
    pub delay: (f32, f32),
}

/// What the window reads while a search runs.
#[derive(Default)]
pub struct SearchProgress {
    done: AtomicUsize,
    total: AtomicUsize,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    found: Vec<Found>,
    /// Why the search ended before its last point, if it did.
    stopped_by: Option<PanoError>,
    running: bool,
}

#[derive(Clone, Debug)]
pub struct SearchSnapshot {
    pub done: usize,
    pub total: usize,
    pub found: Vec<Found>,
    pub stopped_by: Option<PanoError>,
    pub running: bool,
}

impl SearchProgress {
    pub fn snapshot(&self) -> SearchSnapshot {
        let g = self.inner.lock().unwrap();
        SearchSnapshot {
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            found: g.found.clone(),
            stopped_by: g.stopped_by.clone(),
            running: g.running,
        }
    }

    fn begin(&self, total: usize) {
        *self.inner.lock().unwrap() = Inner { running: true, ..Inner::default() };
        self.done.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }

    fn finish(&self, stopped_by: Option<PanoError>) {
        let mut g = self.inner.lock().unwrap();
        g.running = false;
        g.stopped_by = stopped_by;
    }
}

/// Search every point of `area`'s grid, coarse to fine. What was found stays in `progress` when the search ends early:
/// a throttle, a network failure and a stop all keep the panoramas gathered so far.
pub fn run(area: &Area, opts: &SearchOptions, net: &Net, progress: &SearchProgress, abort: &AtomicBool) {
    let points = match area.grid(opts.step_m) {
        Ok(p) => p,
        Err(_) => {
            progress.begin(0);
            progress.finish(Some(PanoError::new(ErrKind::Parse, "the area has no usable grid")));
            return;
        }
    };
    progress.begin(points.len());
    let radius = opts.step_m * 0.8;
    let mut seen: HashSet<String> = HashSet::new();
    let mut stopped_by = None;
    for (i, point) in points.iter().enumerate() {
        if abort.load(Ordering::Relaxed) {
            break;
        }
        if i > 0 && net::sleep(Duration::from_secs_f32(net::between(opts.delay.0, opts.delay.1).max(0.0)), abort) {
            break;
        }
        let answer = net.get_text(&search_url(*point, radius), abort).and_then(|body| {
            // The service answers a throttle with a page, not with a status the caller can tell from a bad request.
            if meta::is_throttle(200, &body) { Err(PanoError::new(ErrKind::TooManyRequests, "the service is limiting this network")) } else { parse(&body) }
        });
        match answer {
            Ok(found) => {
                let mut g = progress.inner.lock().unwrap();
                for f in found {
                    if !opts.keep_outside && f.at.is_some_and(|p| !area.contains(p)) {
                        continue;
                    }
                    if seen.insert(f.pano_id.clone()) {
                        g.found.push(f);
                    }
                }
            }
            Err(e) if e.kind == ErrKind::Aborted => break,
            Err(e) if e.kind == ErrKind::NoImage => {}
            Err(e) => {
                stopped_by = Some(e);
                break;
            }
        }
        progress.done.store(i + 1, Ordering::Relaxed);
    }
    progress.finish(stopped_by);
}

#[cfg(test)]
mod tests {
    use super::*;

    // The shape of a real answer (2026-11-23, a New York street): the junk prefix, then the list, each row led by its id,
    // its position in row[8][0] as [3, lng, lat]. Everything else in a row is left out of the fixture on purpose.
    const ANSWER: &str = r#")]}'
[[["My-1UvpeAVsH8LPRYRmXng",0,1,null,null,null,["https://x/thumbnail?panoid=My-1UvpeAVsH8LPRYRmXng",""],null,[[3,-73.98465799840733,40.717388237938216],[179.88747,90.11254],[1024,768],75],"52cEa_IspILs0w-l6N-QAQ"],
["F:legacy-looking-id",0,1,null,null,null,null,null,[[3,-73.9,40.7]]],
["RcPiEWb07a5ra53LwnqMfA",0,1,null,null,null,null,null,[[3,-73.98340687129497,40.71659782627837]]],
["NoPositionPanoramaId_A",0,1]]]"#;

    #[test]
    fn the_rows_of_an_answer_are_read_with_their_position() {
        let found = parse(ANSWER).unwrap();
        let ids: Vec<&str> = found.iter().map(|f| f.pano_id.as_str()).collect();
        assert_eq!(ids, ["My-1UvpeAVsH8LPRYRmXng", "F:legacy-looking-id", "RcPiEWb07a5ra53LwnqMfA", "NoPositionPanoramaId_A"]);
        let p = found[0].at.unwrap();
        assert!((p.lat - 40.717388237938216).abs() < 1e-12 && (p.lng + 73.98465799840733).abs() < 1e-12);
        assert_eq!(found[3].at, None);
        // A kind that cannot be downloaded is kept for the list, and marked.
        assert_eq!(found.iter().map(|f| f.downloadable).collect::<Vec<_>>(), [true, false, true, true]);
    }

    // Two real rows, cut down (2026-11-23): a classic one and a reference one, with the date in row[21][6][8] and the thumbnail in row[6][0].
    const ROWS: &str = r#")]}'
[[["My-1UvpeAVsH8LPRYRmXng",0,1,null,null,null,["https://streetviewpixels-pa.googleapis.com/v1/thumbnail?panoid=My-1UvpeAVsH8LPRYRmXng&cb_client=x&w=100&h=80&yaw=1&thumbfov=100","",null,[203,100]],null,[[3,-73.98,40.71]],"a","b",null,null,null,null,null,null,null,null,null,"Street View",[null,[2,"x"],[2,2],null,null,[],[3,null,null,null,null,[],1,null,[2019,9,6,20]]]],
["CIHM0ogKEICAgIC496bhBA",10,11,null,null,null,["https://lh3.googleusercontent.com/grass-cs/AAB=w100-h80-k-no-pi-20-ya340-ro-0-fo100","",[8704,4352],[203,100]],null,[[3,-73.98,40.7]],"a","b",null,null,null,null,null,null,null,null,null,"Street View",[null,[10,"x"],[10,2],null,null,[],[2,null,null,[2],null,[],1,null,[2015,11]]]]]]"#;

    #[test]
    fn every_kind_of_id_is_kept_with_its_date_and_a_bigger_thumbnail() {
        let found = parse(ROWS).unwrap();
        assert_eq!(found.len(), 2);
        // Both download: the classic one by its tiles, the reference one as a picture from its own address.
        assert!(found[0].downloadable && found[1].downloadable);
        assert!(found[0].by_google() && !found[1].by_google());
        assert_eq!(found[0].picture, None);
        assert_eq!(found[1].picture.as_deref(), Some("https://lh3.googleusercontent.com/grass-cs/AAB"));
        assert_eq!(found[0].line(), "My-1UvpeAVsH8LPRYRmXng");
        assert_eq!(found[1].line(), "CIHM0ogKEICAgIC496bhBA https://lh3.googleusercontent.com/grass-cs/AAB");
        assert_eq!(found[0].date.as_deref(), Some("2019-09-06"));
        assert_eq!(found[1].date.as_deref(), Some("2015-11"));
        assert!(found[0].thumb.as_deref().unwrap().contains("&w=100&h=80&"), "{:?}", found[0].thumb);
        assert!(bigger_thumb(found[0].thumb.as_deref().unwrap()).contains("&w=480&h=300&"));
        assert!(bigger_thumb(found[1].thumb.as_deref().unwrap()).contains("=w480-h300-"));
        assert_eq!(found[0].at.map(|p| p.lat), Some(40.71));
    }

    #[test]
    fn a_reference_row_without_a_picture_address_is_listed_but_not_downloadable() {
        let body = r#")]}'
[[["CIHM0ogKEICAgIC496bhBA",10,11,null,null,null,["https://elsewhere.example/x=w100-h80","",[8704,4352]],null,[[3,1.0,47.0]]],
["CIHM0ogKEICAgIC496bhBB",10,11]]]"#;
        let found = parse(body).unwrap();
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|f| !f.downloadable && f.picture.is_none()));
    }

    #[test]
    fn a_picture_address_loses_its_size_part_only() {
        assert_eq!(picture_base("https://lh3.googleusercontent.com/grass-cs/AB_c-d=w100-h80-k-no-pi-20"), Some("https://lh3.googleusercontent.com/grass-cs/AB_c-d".to_owned()));
        assert_eq!(picture_base("https://lh3.googleusercontent.com/grass-cs/AB_c-d"), None, "no size part to cut, no address to trust");
        assert_eq!(picture_base("https://example.com/x=w1"), None);
    }

    #[test]
    fn a_place_with_no_coverage_is_an_empty_list_not_an_error() {
        assert_eq!(parse(")]}'\n[[]]").unwrap(), vec![]);
    }

    #[test]
    fn an_answer_that_is_not_the_expected_shape_is_a_readable_error() {
        assert_eq!(parse("<html>Sorry</html>").unwrap_err().kind, ErrKind::Parse);
        assert_eq!(parse(")]}'\n{\"a\":1}").unwrap_err().kind, ErrKind::Parse);
        assert_eq!(parse(")]}'\n[5]").unwrap_err().kind, ErrKind::Parse);
    }

    #[test]
    fn the_answer_for_a_place_with_no_coverage_is_an_empty_list() {
        // The real answer, an ocean point.
        assert_eq!(parse(")]}'\n[null,0,null,\"E7wEa5SsIcLI7NMPv_P3cA\",null,null,null,null,null,null,1]").unwrap(), vec![]);
    }

    #[test]
    fn the_request_carries_the_point_and_the_radius() {
        let u = search_url(Point { lat: 40.7165, lng: -73.9834 }, 160.4);
        assert!(u.contains("!9m2!2d-73.983400!3d40.716500!10d160"), "{u}");
    }

    /// LIVE, by hand: one search request at a street with coverage, through the same client the downloads use.
    /// `cargo test -p panorama-downloader-engine live_search -- --ignored --nocapture`
    #[test]
    #[ignore = "live: reads the network"]
    fn live_search_at_one_point() {
        let net = Net::new(Duration::from_secs(30));
        // PNRD_AT="lat,lng" asks somewhere else (to see what a place with no coverage answers).
        let at = std::env::var("PNRD_AT").ok().and_then(|v| {
            let (a, b) = v.split_once(',')?;
            Some(Point { lat: a.trim().parse().ok()?, lng: b.trim().parse().ok()? })
        });
        let url = search_url(at.unwrap_or(Point { lat: 40.7165, lng: -73.9834 }), 160.0);
        match net.get_once(&url) {
            Ok((status, body)) => {
                let text = String::from_utf8_lossy(&body);
                println!("status {status}, {} bytes, starts: {}", body.len(), text.chars().take(200).collect::<String>().replace('\n', " "));
                let found = parse(&text).unwrap_or_else(|e| panic!("{e:?}"));
                println!("{} panoramas, first: {:?}", found.len(), found.first());
                assert!(!found.is_empty());
            }
            Err(e) => panic!("{e:?}"),
        }
    }

    #[test]
    fn a_throttle_page_is_told_from_an_answer() {
        assert!(meta::is_throttle(200, "<p>... but your computer or network may be sending automated queries ... https://support.google.com/websearch/answer/86640"));
        assert!(!meta::is_throttle(200, ANSWER));
    }
}
