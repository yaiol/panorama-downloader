//! A 360° picture (equirectangular) cut into the six square faces of a cube around the viewer.
//!
//! The faces are named as a viewer standing in the middle would call them: `front` is the middle of the picture, `right`, `back`
//! and `left` follow turning clockwise, `up` and `down` are the sky and the ground. Each face is a 90° x 90° view (a rectilinear
//! picture), so its edges join the neighbours' without a gap.

use crate::error::{ErrKind, PanoError};
use image::RgbImage;
use std::path::{Path, PathBuf};

/// The faces in the order `faces` returns them.
pub const NAMES: [&str; 6] = ["front", "right", "back", "left", "up", "down"];

/// A face is no larger than this: a bigger source gains nothing visible and a face this size is a ~16 MP picture.
const MAX_FACE: u32 = 4096;

/// The direction a pixel of a face looks along: `a` is the horizontal position and `b` the vertical one, both in -1..1
/// (right and up are positive); x is right, y is up, z is forward.
fn direction(face: usize, a: f64, b: f64) -> (f64, f64, f64) {
    match face {
        0 => (a, b, 1.0),
        1 => (1.0, b, -a),
        2 => (-a, b, -1.0),
        3 => (-1.0, b, a),
        4 => (a, 1.0, -b),
        _ => (a, -1.0, b),
    }
}

/// The colour of the source picture along a direction, blended between the four pixels around it. The horizontal edges wrap.
fn sample(src: &RgbImage, (x, y, z): (f64, f64, f64)) -> [u8; 3] {
    let (w, h) = (src.width() as f64, src.height() as f64);
    let lon = x.atan2(z);
    let lat = (y / (x * x + y * y + z * z).sqrt()).clamp(-1.0, 1.0).asin();
    let u = (lon / std::f64::consts::TAU + 0.5) * w - 0.5;
    let v = (0.5 - lat / std::f64::consts::PI) * h - 0.5;
    let (u0, v0) = (u.floor(), v.floor());
    let (fu, fv) = (u - u0, v - v0);
    let at = |ux: f64, vy: f64| {
        let px = (ux.rem_euclid(w)) as u32 % src.width();
        let py = vy.clamp(0.0, h - 1.0) as u32;
        src.get_pixel(px, py).0
    };
    let (p00, p10, p01, p11) = (at(u0, v0), at(u0 + 1.0, v0), at(u0, v0 + 1.0), at(u0 + 1.0, v0 + 1.0));
    let mut out = [0u8; 3];
    for c in 0..3 {
        let top = f64::from(p00[c]) * (1.0 - fu) + f64::from(p10[c]) * fu;
        let bottom = f64::from(p01[c]) * (1.0 - fu) + f64::from(p11[c]) * fu;
        out[c] = (top * (1.0 - fv) + bottom * fv).round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// One face, `size` pixels square.
fn face(src: &RgbImage, which: usize, size: u32) -> RgbImage {
    let mut out = RgbImage::new(size, size);
    for j in 0..size {
        let b = 1.0 - 2.0 * (f64::from(j) + 0.5) / f64::from(size);
        for i in 0..size {
            let a = 2.0 * (f64::from(i) + 0.5) / f64::from(size) - 1.0;
            out.put_pixel(i, j, image::Rgb(sample(src, direction(which, a, b))));
        }
    }
    out
}

/// The six faces, `size` pixels square, in the order of `NAMES` (one thread each).
pub fn faces(src: &RgbImage, size: u32) -> Vec<RgbImage> {
    std::thread::scope(|scope| {
        let work: Vec<_> = (0..6).map(|which| scope.spawn(move || face(src, which, size))).collect();
        work.into_iter().map(|w| w.join().expect("a face thread")).collect()
    })
}

/// A face as wide as a quarter of the picture is wide: a picture this wide has about one pixel per pixel of the source there.
pub fn face_size(source_width: u32) -> u32 {
    (source_width / 4).clamp(64, MAX_FACE)
}

/// The files the faces of a picture are written to: `<name>-front.jpg`, … beside it.
pub fn targets(path: &Path) -> Vec<PathBuf> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    NAMES.iter().map(|n| dir.join(format!("{stem}-{n}.jpg"))).collect()
}

/// Cuts a saved picture into its six faces and writes them beside it. Nothing is overwritten: if any of the six files
/// exists, nothing is written. Returns the files.
pub fn write_faces(path: &Path, quality: u8) -> Result<Vec<PathBuf>, PanoError> {
    let files = targets(path);
    if let Some(taken) = files.iter().find(|f| f.exists()) {
        return Err(PanoError::new(ErrKind::Exists, taken.display().to_string()));
    }
    let src = image::open(path).map_err(|e| PanoError::new(ErrKind::Save, e.to_string()))?.to_rgb8();
    let size = face_size(src.width());
    for (picture, file) in faces(&src, size).iter().zip(&files) {
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, quality).encode_image(picture).map_err(|e| PanoError::new(ErrKind::Encode, e.to_string()))?;
        let part = file.with_extension("jpg.part");
        std::fs::write(&part, bytes).map_err(|e| PanoError::new(ErrKind::Save, e.to_string()))?;
        std::fs::rename(&part, file).map_err(|e| PanoError::new(ErrKind::Save, e.to_string()))?;
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 4:2 picture painted by the cube's own cross: each quarter of the width a different colour, sky and ground apart.
    fn painted() -> RgbImage {
        let (w, h) = (400u32, 200u32);
        RgbImage::from_fn(w, h, |x, y| {
            if y < h / 4 {
                image::Rgb([0, 0, 255]) // sky
            } else if y >= h * 3 / 4 {
                image::Rgb([255, 255, 0]) // ground
            } else {
                // the four sides, each a quarter of the width centred on its direction: the front on the picture's middle,
                // the right a quarter turn after it, the back on the picture's edges, the left a quarter turn before it
                match (((f64::from(x) / f64::from(w) - 0.5 + 0.125) * 4.0).floor() as i32).rem_euclid(4) {
                    0 => image::Rgb([255, 0, 0]),   // front
                    1 => image::Rgb([0, 255, 0]),   // right
                    2 => image::Rgb([255, 0, 255]), // back
                    _ => image::Rgb([255, 128, 0]), // left
                }
            }
        })
    }

    #[test]
    fn each_face_looks_where_its_name_says() {
        let all = faces(&painted(), 64);
        assert_eq!(all.len(), 6);
        let mid = |n: usize| all[n].get_pixel(32, 32).0;
        // A face's middle is the middle of the quarter it looks at.
        assert_eq!(mid(0), [255, 0, 0], "front");
        assert_eq!(mid(1), [0, 255, 0], "right");
        assert_eq!(mid(2), [255, 0, 255], "back");
        assert_eq!(mid(3), [255, 128, 0], "left");
        assert_eq!(mid(4), [0, 0, 255], "up");
        assert_eq!(mid(5), [255, 255, 0], "down");
    }

    #[test]
    fn the_faces_are_written_beside_the_picture_and_never_over_anything() {
        let dir = std::env::temp_dir().join("pnrd-cube-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("pano.png");
        painted().save(&file).unwrap();
        let written = write_faces(&file, 85).unwrap();
        assert_eq!(written.len(), 6);
        assert!(written[0].ends_with("pano-front.jpg") && written[5].ends_with("pano-down.jpg"));
        let first = image::open(&written[0]).unwrap();
        assert_eq!((first.width(), first.height()), (face_size(400), face_size(400)));
        // A second run finds the files and refuses.
        assert_eq!(write_faces(&file, 85).unwrap_err().kind, ErrKind::Exists);
        std::fs::remove_dir_all(&dir).ok();
    }
}
