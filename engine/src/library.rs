//! The pictures already on disk, read back as places: every JPEG of a folder that carries a position is a point on the map.
//! What is read is what `tags` wrote: GPS position, direction, date, the panorama ID.

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// A folder is looked into this many levels down, and no further than this many pictures.
const MAX_DEPTH: usize = 4;
const MAX_FILES: usize = 20_000;

/// One picture with a position.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub path: PathBuf,
    pub lat: f64,
    pub lng: f64,
    /// `yyyy-mm-dd`, from the picture's date.
    pub date: Option<String>,
    /// The panorama ID the file was written with.
    pub pano_id: Option<String>,
    pub width: u32,
    pub height: u32,
    /// The file's direction as written. A downloader writes the north rotation there (see `meta::swap_heading`).
    pub heading: Option<f64>,
    pub bytes: u64,
}

fn number(exif: &exif::Exif, tag: exif::Tag) -> Option<Vec<f64>> {
    match &exif.get_field(tag, exif::In::PRIMARY)?.value {
        exif::Value::Rational(v) => Some(v.iter().map(|r| r.to_f64()).collect()),
        _ => None,
    }
}

fn text(exif: &exif::Exif, tag: exif::Tag) -> Option<String> {
    let value = exif.get_field(tag, exif::In::PRIMARY)?.display_value().to_string();
    let value = value.trim().trim_matches('"').trim().to_owned();
    (!value.is_empty()).then_some(value)
}

/// Degrees, minutes, seconds and the reference letter (`N`/`S`/`E`/`W`) as signed degrees.
fn degrees(exif: &exif::Exif, tag: exif::Tag, reference: exif::Tag, negative: char) -> Option<f64> {
    let parts = number(exif, tag)?;
    let value = parts.first()? + parts.get(1).unwrap_or(&0.0) / 60.0 + parts.get(2).unwrap_or(&0.0) / 3600.0;
    let sign = if text(exif, reference).is_some_and(|r| r.starts_with(negative)) { -1.0 } else { 1.0 };
    value.is_finite().then_some(sign * value)
}

/// One file as a place, or `None` when it is not a picture with a position.
pub fn read(path: &Path) -> Option<Item> {
    let file = File::open(path).ok()?;
    let bytes = file.metadata().ok()?.len();
    let exif = exif::Reader::new().read_from_container(&mut BufReader::new(file)).ok()?;
    let lat = degrees(&exif, exif::Tag::GPSLatitude, exif::Tag::GPSLatitudeRef, 'S')?;
    let lng = degrees(&exif, exif::Tag::GPSLongitude, exif::Tag::GPSLongitudeRef, 'W')?;
    if lat.abs() > 90.0 || lng.abs() > 180.0 {
        return None;
    }
    let (width, height) = image::image_dimensions(path).unwrap_or((0, 0));
    Some(Item {
        path: path.to_path_buf(),
        lat,
        lng,
        date: text(&exif, exif::Tag::DateTimeOriginal).map(|d| d.chars().take(10).collect::<String>().replace(':', "-")),
        pano_id: text(&exif, exif::Tag::ImageUniqueID),
        width,
        height,
        heading: number(&exif, exif::Tag::GPSImgDirection).and_then(|v| v.first().copied()),
        bytes,
    })
}

fn is_jpeg(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg"))
}

fn walk(dir: &Path, depth: usize, files: &mut Vec<PathBuf>, abort: &AtomicBool) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if abort.load(Ordering::Relaxed) || files.len() >= MAX_FILES {
            return;
        }
        if path.is_dir() {
            if depth < MAX_DEPTH {
                walk(&path, depth + 1, files, abort);
            }
        } else if is_jpeg(&path) {
            files.push(path);
        }
    }
}

/// Every picture with a position in a folder and the folders under it, in file-name order.
pub fn scan(dir: &Path, abort: &AtomicBool) -> Vec<Item> {
    let mut files = Vec::new();
    walk(dir, 0, &mut files, abort);
    files.iter().filter_map(|p| read(p)).collect()
}

/// The given files as places (the pictures a batch has just saved).
pub fn read_all(paths: &[PathBuf]) -> Vec<Item> {
    paths.iter().filter(|p| is_jpeg(p)).filter_map(|p| read(p)).collect()
}

/// The places as a GeoJSON `FeatureCollection` of points.
pub fn geojson(items: &[Item]) -> String {
    let features: Vec<serde_json::Value> = items
        .iter()
        .map(|i| {
            serde_json::json!({
                "type": "Feature",
                "geometry": { "type": "Point", "coordinates": [i.lng, i.lat] },
                "properties": {
                    "file": i.path.display().to_string(),
                    "panoramaId": i.pano_id,
                    "date": i.date,
                    "width": i.width,
                    "height": i.height,
                    "heading": i.heading,
                },
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::json!({ "type": "FeatureCollection", "features": features })).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags;

    #[test]
    fn a_tagged_picture_is_read_back_as_a_place_and_a_plain_one_is_skipped() {
        let dir = std::env::temp_dir().join("pnrd-library-test");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let mut bare = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bare).encode_image(&image::RgbImage::new(8, 4)).unwrap();
        let facts = tags::Facts { pano_id: "RcPiEWb07a5ra53LwnqMfA", software: "1.0.0", lat: 40.716_5, lng: -73.983_4, elevation: None, heading: 123.0, copyright: None, date: Some((2019, 4, 0)), width: 8, height: 4 };
        let tagged = tags::tag_jpeg(bare, &facts, &tags::TagFlags::default());
        std::fs::write(dir.join("sub").join("a.JPG"), &tagged).unwrap();
        let mut plain = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut plain).encode_image(&image::RgbImage::new(8, 4)).unwrap();
        std::fs::write(dir.join("b.jpg"), &plain).unwrap();
        std::fs::write(dir.join("c.txt"), "x").unwrap();

        let items = scan(&dir, &AtomicBool::new(false));
        assert_eq!(items.len(), 1);
        let i = &items[0];
        assert!((i.lat - 40.716506).abs() < 1e-3 && (i.lng + 73.98).abs() < 0.05, "{} {}", i.lat, i.lng);
        assert_eq!(i.date.as_deref(), Some("2019-04-01"));
        assert_eq!(i.pano_id.as_deref(), Some("RcPiEWb07a5ra53LwnqMfA"));
        assert!((i.heading.unwrap() - 123.0).abs() < 1.0);
        assert!(geojson(&items).contains("\"Point\""));
        std::fs::remove_dir_all(&dir).ok();
    }
}
