//! What a JPEG carries beyond its pixels: EXIF (where, which way, when, who owns it) and the 360° XMP packet.
//!
//! Built by hand, because the set is small and fixed: one little-endian TIFF block with three IFDs (main, EXIF,
//! GPS), wrapped in an APP1 segment; and a second APP1 segment with the GPano XMP that makes viewers treat the
//! file as an equirectangular panorama.

use serde::{Deserialize, Serialize};

/// Which facts go into the file. Each is a switch in the options.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct TagFlags {
    pub pano_id: bool,
    pub software: bool,
    pub direction: bool,
    pub location: bool,
    pub elevation: bool,
    pub copyright: bool,
    pub date: bool,
    /// The GPano XMP packet (360° viewers).
    pub xmp360: bool,
}

impl Default for TagFlags {
    fn default() -> Self {
        Self { pano_id: true, software: true, direction: true, location: true, elevation: true, copyright: true, date: true, xmp360: true }
    }
}

/// The facts about one panorama that can be written.
pub struct Facts<'a> {
    pub pano_id: &'a str,
    pub software: &'a str,
    pub lat: f64,
    pub lng: f64,
    pub elevation: Option<f64>,
    /// Degrees clockwise from north that the picture's centre looks at.
    pub heading: f64,
    pub copyright: Option<&'a str>,
    pub date: Option<(i32, u32, u32)>,
    pub width: u32,
    pub height: u32,
}

const ASCII: u16 = 2;
const BYTE: u16 = 1;
const LONG: u16 = 4;
const RATIONAL: u16 = 5;
const UNDEFINED: u16 = 7;

struct Entry {
    tag: u16,
    typ: u16,
    count: u32,
    data: Vec<u8>,
}

fn ascii(tag: u16, text: &str) -> Entry {
    let mut data = text.as_bytes().to_vec();
    data.push(0);
    Entry { tag, typ: ASCII, count: data.len() as u32, data }
}

fn long(tag: u16, v: u32) -> Entry {
    Entry { tag, typ: LONG, count: 1, data: v.to_le_bytes().to_vec() }
}

fn rationals(tag: u16, parts: &[(u32, u32)]) -> Entry {
    let mut data = Vec::new();
    for (n, d) in parts {
        data.extend_from_slice(&n.to_le_bytes());
        data.extend_from_slice(&d.to_le_bytes());
    }
    Entry { tag, typ: RATIONAL, count: parts.len() as u32, data }
}

fn dms(tag: u16, degrees: f64) -> Entry {
    let v = degrees.abs();
    let d = v.floor();
    let m = ((v - d) * 60.0).floor();
    let s = ((v - d) * 60.0 - m) * 60.0;
    rationals(tag, &[(d as u32, 1), (m as u32, 1), ((s * 1_000_000.0).round() as u32, 1_000_000)])
}

fn size(entries: &[Entry]) -> usize {
    2 + 12 * entries.len() + 4 + entries.iter().map(|e| if e.data.len() > 4 { e.data.len() + e.data.len() % 2 } else { 0 }).sum::<usize>()
}

/// One IFD that starts at `start` in the TIFF block. Entries must already be sorted by tag.
fn encode(entries: &[Entry], start: usize) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut data_at = start + 2 + 12 * entries.len() + 4;
    let mut tail = Vec::new();
    for e in entries {
        out.extend_from_slice(&e.tag.to_le_bytes());
        out.extend_from_slice(&e.typ.to_le_bytes());
        out.extend_from_slice(&e.count.to_le_bytes());
        if e.data.len() <= 4 {
            let mut inline = e.data.clone();
            inline.resize(4, 0);
            out.extend_from_slice(&inline);
        } else {
            out.extend_from_slice(&(data_at as u32).to_le_bytes());
            tail.extend_from_slice(&e.data);
            if e.data.len() % 2 == 1 {
                tail.push(0);
            }
            data_at += e.data.len() + e.data.len() % 2;
        }
    }
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&tail);
    out
}

fn date_text(d: (i32, u32, u32)) -> (String, String) {
    let day = if d.2 == 0 { 1 } else { d.2 };
    let date = format!("{:04}:{:02}:{:02}", d.0, d.1, day);
    (date.clone(), format!("{date} 00:00:00"))
}

/// The EXIF APP1 payload (starting `Exif\0\0`), or `None` when no switch asks for anything.
fn exif_block(f: &Facts, flags: &TagFlags) -> Option<Vec<u8>> {
    let mut main: Vec<Entry> = Vec::new();
    let mut exif: Vec<Entry> = Vec::new();
    let mut gps: Vec<Entry> = Vec::new();
    let when = f.date.filter(|d| flags.date && d.0 > 0 && d.1 > 0).map(date_text);
    if let Some((_, stamp)) = &when {
        main.push(ascii(0x0132, stamp));
        exif.push(ascii(0x9003, stamp));
    }
    if flags.software {
        main.push(ascii(0x0131, "Panorama Downloader"));
        let comment = format!("Downloaded with Panorama Downloader {}", f.software);
        let mut text = b"ASCII\0\0\0".to_vec();
        text.extend_from_slice(comment.as_bytes());
        exif.push(Entry { tag: 0x9286, typ: UNDEFINED, count: text.len() as u32, data: text });
    }
    if flags.copyright && let Some(c) = f.copyright.filter(|c| !c.is_empty()) {
        main.push(ascii(0x8298, c));
    }
    if flags.pano_id {
        exif.push(ascii(0xA420, f.pano_id));
    }
    if flags.location {
        gps.push(Entry { tag: 0x0000, typ: BYTE, count: 4, data: vec![2, 3, 0, 0] });
        gps.push(ascii(0x0001, if f.lat < 0.0 { "S" } else { "N" }));
        gps.push(dms(0x0002, f.lat));
        gps.push(ascii(0x0003, if f.lng < 0.0 { "W" } else { "E" }));
        gps.push(dms(0x0004, f.lng));
    }
    if flags.elevation && let Some(e) = f.elevation {
        gps.push(Entry { tag: 0x0005, typ: BYTE, count: 1, data: vec![u8::from(e < 0.0)] });
        gps.push(rationals(0x0006, &[((e.abs() * 1000.0).round() as u32, 1000)]));
    }
    if flags.direction {
        gps.push(ascii(0x0010, "T"));
        gps.push(rationals(0x0011, &[((f.heading.rem_euclid(360.0) * 1000.0).round() as u32, 1000)]));
    }
    if flags.location && let Some((date, _)) = when.as_ref() {
        gps.push(ascii(0x001D, date));
    }
    if main.is_empty() && exif.is_empty() && gps.is_empty() {
        return None;
    }
    // The pointers are fixed-size entries, so the layout is known before their values are.
    if !exif.is_empty() {
        main.push(long(0x8769, 0));
    }
    if !gps.is_empty() {
        main.push(long(0x8825, 0));
    }
    main.sort_by_key(|e| e.tag);
    exif.sort_by_key(|e| e.tag);
    gps.sort_by_key(|e| e.tag);
    let main_start = 8;
    let exif_start = main_start + size(&main);
    let gps_start = exif_start + if exif.is_empty() { 0 } else { size(&exif) };
    for e in &mut main {
        match e.tag {
            0x8769 => e.data = (exif_start as u32).to_le_bytes().to_vec(),
            0x8825 => e.data = (gps_start as u32).to_le_bytes().to_vec(),
            _ => {}
        }
    }
    let mut tiff = b"II*\0".to_vec();
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&encode(&main, main_start));
    if !exif.is_empty() {
        tiff.extend_from_slice(&encode(&exif, exif_start));
    }
    if !gps.is_empty() {
        tiff.extend_from_slice(&encode(&gps, gps_start));
    }
    let mut payload = b"Exif\0\0".to_vec();
    payload.extend_from_slice(&tiff);
    Some(payload)
}

fn xmp_packet(width: u32, height: u32) -> Vec<u8> {
    let mut data = b"http://ns.adobe.com/xap/1.0/\0".to_vec();
    data.extend_from_slice(
        format!(
            "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n  <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n    <rdf:Description rdf:about=\"\"\n      xmlns:GPano=\"http://ns.google.com/photos/1.0/panorama/\"\n      GPano:FullPanoHeightPixels=\"{height}\"\n      GPano:FullPanoWidthPixels=\"{width}\"\n      GPano:ProjectionType=\"equirectangular\"\n      GPano:UsePanoramaViewer=\"True\" />\n  </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>"
        )
        .as_bytes(),
    );
    data
}

fn app1(payload: &[u8]) -> Option<Vec<u8>> {
    let len = payload.len() + 2;
    if len > 0xFFFF {
        return None;
    }
    let mut seg = vec![0xFF, 0xE1];
    seg.extend_from_slice(&(len as u16).to_be_bytes());
    seg.extend_from_slice(payload);
    Some(seg)
}

/// `jpeg` with the chosen tags inserted right after its start marker. A file that is not a JPEG comes back as it was.
pub fn tag_jpeg(jpeg: Vec<u8>, f: &Facts, flags: &TagFlags) -> Vec<u8> {
    if jpeg.len() < 2 || jpeg[0] != 0xFF || jpeg[1] != 0xD8 {
        return jpeg;
    }
    let mut segments = Vec::new();
    if let Some(seg) = exif_block(f, flags).and_then(|p| app1(&p)) {
        segments.extend_from_slice(&seg);
    }
    if flags.xmp360 && let Some(seg) = app1(&xmp_packet(f.width, f.height)) {
        segments.extend_from_slice(&seg);
    }
    let mut out = Vec::with_capacity(jpeg.len() + segments.len());
    out.extend_from_slice(&jpeg[..2]);
    out.extend_from_slice(&segments);
    out.extend_from_slice(&jpeg[2..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> Facts<'static> {
        Facts { pano_id: "RcPiEWb07a5ra53LwnqMfA", software: "1.0.0", lat: 40.716_5, lng: -73.983_4, elevation: Some(12.5), heading: 123.0, copyright: Some("© 2019 Google"), date: Some((2019, 4, 0)), width: 1024, height: 512 }
    }

    fn tiny_jpeg() -> Vec<u8> {
        let img = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 100, 50]));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80).encode_image(&img).unwrap();
        out
    }

    fn field(exif: &exif::Exif, tag: exif::Tag, ifd: exif::In) -> String {
        exif.get_field(tag, ifd).map(|f| f.display_value().with_unit(exif).to_string()).unwrap_or_default()
    }

    #[test]
    fn the_exif_reads_back_with_a_real_reader() {
        let jpeg = tag_jpeg(tiny_jpeg(), &facts(), &TagFlags::default());
        let exif = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(&jpeg)).expect("a reader finds the EXIF");
        assert!(field(&exif, exif::Tag::GPSLatitudeRef, exif::In::PRIMARY).contains('N'));
        assert!(field(&exif, exif::Tag::GPSLatitude, exif::In::PRIMARY).starts_with("40 deg 42 min 59.4"), "{}", field(&exif, exif::Tag::GPSLatitude, exif::In::PRIMARY));
        assert!(field(&exif, exif::Tag::GPSLongitudeRef, exif::In::PRIMARY).contains('W'));
        assert!(field(&exif, exif::Tag::GPSLongitude, exif::In::PRIMARY).starts_with("73 deg 59 min"));
        assert!(field(&exif, exif::Tag::GPSImgDirection, exif::In::PRIMARY).starts_with("123"));
        assert!(field(&exif, exif::Tag::GPSAltitude, exif::In::PRIMARY).starts_with("12.5"));
        assert!(field(&exif, exif::Tag::DateTimeOriginal, exif::In::PRIMARY).contains("2019-04-01 00:00:00"));
        assert!(field(&exif, exif::Tag::Copyright, exif::In::PRIMARY).contains("Google"));
        assert!(field(&exif, exif::Tag::ImageUniqueID, exif::In::PRIMARY).contains("RcPiEWb07a5ra53LwnqMfA"));
        assert!(field(&exif, exif::Tag::Software, exif::In::PRIMARY).contains("Panorama Downloader"));
    }

    #[test]
    fn the_xmp_packet_names_the_projection_and_the_size() {
        let jpeg = tag_jpeg(tiny_jpeg(), &facts(), &TagFlags::default());
        let text = String::from_utf8_lossy(&jpeg);
        assert!(text.contains("GPano:ProjectionType=\"equirectangular\""));
        assert!(text.contains("GPano:FullPanoWidthPixels=\"1024\""));
        assert!(text.contains("GPano:FullPanoHeightPixels=\"512\""));
    }

    #[test]
    fn the_picture_still_decodes_with_tags_in() {
        let jpeg = tag_jpeg(tiny_jpeg(), &facts(), &TagFlags::default());
        assert_eq!(image::load_from_memory(&jpeg).unwrap().width(), 8);
    }

    #[test]
    fn switches_off_write_nothing() {
        let off = TagFlags { pano_id: false, software: false, direction: false, location: false, elevation: false, copyright: false, date: false, xmp360: false };
        let plain = tiny_jpeg();
        assert_eq!(tag_jpeg(plain.clone(), &facts(), &off), plain);
    }

    #[test]
    fn a_south_west_position_carries_its_references() {
        let mut f = facts();
        f.lat = -33.9;
        f.lng = 151.2;
        f.elevation = Some(-2.0);
        let jpeg = tag_jpeg(tiny_jpeg(), &f, &TagFlags::default());
        let exif = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(&jpeg)).unwrap();
        assert!(field(&exif, exif::Tag::GPSLatitudeRef, exif::In::PRIMARY).contains('S'));
        assert!(field(&exif, exif::Tag::GPSLongitudeRef, exif::In::PRIMARY).contains('E'));
        assert!(field(&exif, exif::Tag::GPSAltitudeRef, exif::In::PRIMARY).to_lowercase().contains("below"));
    }

    #[test]
    fn not_a_jpeg_is_returned_unchanged() {
        let png = vec![0x89, b'P', b'N', b'G'];
        assert_eq!(tag_jpeg(png.clone(), &facts(), &TagFlags::default()), png);
    }
}
