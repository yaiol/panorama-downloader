//! A batch: the options, what the window may read while it runs, and the download of each panorama.
//!
//! The engine never calls the window back. A batch runs on one thread and writes into `Progress`; the window
//! reads `Progress::snapshot` on a timer. Stopping is one flag.

use crate::city;
use crate::error::{ErrKind, PanoError, unsupported};
use crate::ids::{self, Kind};
use crate::library;
use crate::meta::{self, Meta, TILE};
use crate::net::{self, Net};
use crate::tags::{self, Facts, TagFlags};
use crate::tokens::{self, Fields};
use image::{GenericImage, GenericImageView, RgbImage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Jpg,
    Png,
    Webp,
}

impl Format {
    pub fn ext(self) -> &'static str {
        match self {
            Format::Jpg => "jpg",
            Format::Png => "png",
            Format::Webp => "webp",
        }
    }
}

/// A from-to range of seconds.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub struct Delay {
    pub from: f32,
    pub to: f32,
}

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    /// Where and under what name: the picked destination's, put here when a download starts, so never saved with these.
    /// The folder the pictures go in.
    #[serde(skip)]
    pub dir: String,
    /// The file name, from tokens (`tokens::expand`).
    #[serde(skip, default = "default_pattern")]
    pub pattern: String,
    /// Each picture goes into a sub-folder of `dir` named after its town.
    #[serde(skip)]
    pub city_folder: bool,
    pub zoom: u32,
    pub format: Format,
    /// JPEG quality, 1-100.
    pub quality: u8,
    /// Shrink wider pictures to this width (0 = keep the size).
    pub scale_width: u32,
    pub tags: TagFlags,
    /// A `.metadata.json` beside each picture.
    pub sidecar: bool,
    pub tile_delay: Delay,
    pub pano_delay: Delay,
    /// Tiles fetched at the same time inside one panorama.
    pub workers: usize,
    /// A tile or a whole request gives up after this many seconds.
    pub timeout_secs: u64,
    /// A failed panorama is skipped and the batch goes on (else the batch stops).
    pub skip_errors: bool,
}

fn default_pattern() -> String {
    tokens::DEFAULT_PATTERN.to_owned()
}

impl Default for Options {
    fn default() -> Self {
        Self {
            dir: String::new(),
            pattern: default_pattern(),
            city_folder: false,
            zoom: 5,
            format: Format::Jpg,
            quality: 85,
            scale_width: 0,
            tags: TagFlags::default(),
            sidecar: false,
            tile_delay: Delay { from: 0.0, to: 0.0 },
            pano_delay: Delay { from: 1.0, to: 2.0 },
            workers: 3,
            timeout_secs: 120,
            skip_errors: true,
        }
    }
}

/// Where a running batch is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Stage {
    Idle,
    /// Waiting between two panoramas.
    Waiting,
    Meta,
    Tiles,
    Stitching,
    /// Scaling and compressing: one call with no steps to count, so the window shows the time spent.
    Encoding,
    Saving,
    Done,
    Stopped,
}

/// A saved picture.
#[derive(Clone, PartialEq, Debug)]
pub struct Saved {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub lat: f64,
    pub lng: f64,
    pub date: Option<(i32, u32, u32)>,
}

/// What became of one line of the input.
#[derive(Clone, PartialEq, Debug)]
pub struct Outcome {
    pub input: String,
    pub pano_id: Option<String>,
    pub result: Result<Saved, PanoError>,
}

/// Everything the window reads while a batch runs.
#[derive(Default)]
pub struct Progress {
    inner: Mutex<Inner>,
    tiles_done: AtomicUsize,
    tiles_total: AtomicUsize,
}

struct Inner {
    stage: Stage,
    /// When the stage began.
    since: Instant,
    index: usize,
    count: usize,
    outcomes: Vec<Outcome>,
}

impl Default for Inner {
    fn default() -> Self {
        Self { stage: Stage::Idle, since: Instant::now(), index: 0, count: 0, outcomes: Vec::new() }
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub stage: Stage,
    /// The panorama being worked on (0-based) and how many there are.
    pub index: usize,
    pub count: usize,
    /// Steps done and to do in the stage: tiles fetched, then tiles laid on the picture.
    pub tiles_done: usize,
    pub tiles_total: usize,
    /// Seconds since the stage began.
    pub stage_secs: u64,
    pub outcomes: Vec<Outcome>,
}

impl Progress {
    pub fn snapshot(&self) -> Snapshot {
        let g = self.inner.lock().unwrap();
        Snapshot {
            stage: g.stage,
            index: g.index,
            count: g.count,
            tiles_done: self.tiles_done.load(Ordering::Relaxed),
            tiles_total: self.tiles_total.load(Ordering::Relaxed),
            stage_secs: g.since.elapsed().as_secs(),
            outcomes: g.outcomes.clone(),
        }
    }

    /// True while a batch is between its start and its end.
    pub fn busy(&self) -> bool {
        !matches!(self.inner.lock().unwrap().stage, Stage::Idle | Stage::Done | Stage::Stopped)
    }

    fn begin(&self, count: usize) {
        let mut g = self.inner.lock().unwrap();
        *g = Inner { stage: Stage::Waiting, since: Instant::now(), index: 0, count, outcomes: Vec::new() };
        self.tiles_done.store(0, Ordering::Relaxed);
        self.tiles_total.store(0, Ordering::Relaxed);
    }

    fn stage(&self, stage: Stage) {
        let mut g = self.inner.lock().unwrap();
        g.stage = stage;
        g.since = Instant::now();
    }

    fn at(&self, index: usize) {
        self.inner.lock().unwrap().index = index;
    }

    fn push(&self, outcome: Outcome) {
        self.inner.lock().unwrap().outcomes.push(outcome);
    }
}

/// What is wrong with a batch before any request is sent, or `None`.
pub fn check(opts: &Options, ids: usize) -> Option<PanoError> {
    if opts.dir.trim().is_empty() {
        return Some(PanoError::new(ErrKind::Save, "no folder"));
    }
    if ids > 1 && !tokens::is_unique_per_pano(&opts.pattern) {
        return Some(PanoError::new(ErrKind::PatternNotUnique, opts.pattern.clone()));
    }
    None
}

/// Run a batch to its end, or until `abort` is set. The result of every line lands in `progress`.
pub fn run(inputs: &[String], opts: &Options, progress: &Progress, abort: &AtomicBool) {
    progress.begin(inputs.len());
    let net = Net::new(Duration::from_secs(opts.timeout_secs.max(5)));
    for (index, input) in inputs.iter().enumerate() {
        progress.at(index);
        if abort.load(Ordering::Relaxed) {
            break;
        }
        if index > 0 {
            progress.stage(Stage::Waiting);
            if net::sleep(Duration::from_secs_f32(net::between(opts.pano_delay.from, opts.pano_delay.to).max(0.0)), abort) {
                break;
            }
        }
        let (pano_id, result) = if let Some((id, address)) = ids::split_reference_line(input) {
            let r = download_reference(&id, &address, index, opts, &net, progress, abort);
            (Some(id), r)
        } else {
            match id_of(input, &net, abort) {
                Err(e) => (None, Err(e)),
                Ok(id) => {
                    let r = download_one(&id, index, opts, &net, progress, abort);
                    (Some(id), r)
                }
            }
        };
        let aborted = matches!(&result, Err(e) if e.kind == ErrKind::Aborted);
        let failed = result.is_err();
        if !aborted {
            progress.push(Outcome { input: input.clone(), pano_id, result });
        }
        if aborted || (failed && !opts.skip_errors) {
            break;
        }
    }
    progress.stage(if abort.load(Ordering::Relaxed) { Stage::Stopped } else { Stage::Done });
}

/// The panorama ID of one pasted line. A short link holds none in its text, so it is opened and its redirects are
/// read until an address holds one; a short link that leads to a place and not to a panorama is a readable error.
pub fn id_of(input: &str, net: &Net, abort: &AtomicBool) -> Result<String, PanoError> {
    match ids::from_input(input) {
        Err(ids::InputError::ShortLink) => {
            let to = net.resolve_short(input.trim(), abort, |url| ids::from_input(url).is_ok())?;
            match to {
                Some(url) => ids::from_input(&url).map_err(PanoError::from),
                None => Err(PanoError::new(ErrKind::ShortLink, "")),
            }
        }
        other => other.map_err(PanoError::from),
    }
}

/// What the list shows about a panorama before anything is downloaded.
#[derive(Clone, PartialEq, Debug)]
pub struct Looked {
    /// What `run` is given to download it: the ID, or the whole reference line.
    pub line: String,
    pub pano_id: String,
    pub lat: f64,
    pub lng: f64,
    pub date: Option<(i32, u32, u32)>,
    /// A small JPEG of the whole picture; `None` when it could not be had (the panorama can still be downloaded).
    pub thumb: Option<Vec<u8>>,
}

/// Ask about one line without downloading it: where and when it was taken, and a small picture of it. A kind that cannot
/// be downloaded is refused here, with the same error the download would give.
pub fn look(input: &str, net: &Net, abort: &AtomicBool) -> Result<Looked, PanoError> {
    let reference = ids::split_reference_line(input);
    let id = match &reference {
        Some((id, _)) => id.clone(),
        None => {
            let id = id_of(input, net, abort)?;
            match ids::kind(&id) {
                Some(Kind::Classic) => id,
                Some(other) => return Err(unsupported(other)),
                None => return Err(PanoError::new(ErrKind::NotAnId, id)),
            }
        }
    };
    let body = net.get_text(&meta::meta_url(&id), abort)?;
    let meta = meta::parse(&id, &body)?;
    let thumb = match &reference {
        Some((_, address)) => uploaded_jpeg(address, THUMB_WIDTH, net, abort).ok(),
        // Zoom 0 is the smallest the service has: one or two tiles.
        None => served_jpeg(&meta, 0, THUMB_WIDTH, 75, net, abort).ok(),
    };
    if abort.load(Ordering::Relaxed) {
        return Err(PanoError::aborted());
    }
    let line = reference.map_or_else(|| id.clone(), |(id, address)| ids::reference_line(&id, &address));
    Ok(Looked { line, pano_id: id, lat: meta.lat, lng: meta.lng, date: meta.date, thumb })
}

/// A medium picture of a panorama that is not saved (a JPEG `PREVIEW_WIDTH` px wide at most). `line` is what `look`
/// answered for it.
pub fn preview_line(line: &str, net: &Net, abort: &AtomicBool) -> Result<Vec<u8>, PanoError> {
    if let Some((_, address)) = ids::split_reference_line(line) {
        return uploaded_jpeg(&address, PREVIEW_WIDTH, net, abort);
    }
    let id = id_of(line, net, abort)?;
    let body = net.get_text(&meta::meta_url(&id), abort)?;
    // Zoom 0 is narrower than the preview (416 or 512 px), zoom 1 is not.
    served_jpeg(&meta::parse(&id, &body)?, 1, PREVIEW_WIDTH, 80, net, abort)
}

/// An uploaded picture, asked for at its own address, `width` px wide.
fn uploaded_jpeg(address: &str, width: u32, net: &Net, abort: &AtomicBool) -> Result<Vec<u8>, PanoError> {
    net.get_tile(&format!("{address}=w{width}-h{}", width / 2), abort)
}

/// A classic panorama from the tiles of a low zoom level, no wider than `width`.
fn served_jpeg(meta: &Meta, zoom: u32, width: u32, quality: u8, net: &Net, abort: &AtomicBool) -> Result<Vec<u8>, PanoError> {
    let grid = meta::grid(meta, zoom);
    let progress = Progress::default();
    let tiles = fetch_tiles(meta, &grid, &Options::default(), net, &progress, abort)?;
    shrunk_jpeg(stitch(&tiles, grid.width, grid.height, grid.cols, &progress.tiles_done)?, width, quality)
}

fn download_one(id: &str, index: usize, opts: &Options, net: &Net, progress: &Progress, abort: &AtomicBool) -> Result<Saved, PanoError> {
    match ids::kind(id) {
        Some(Kind::Classic) => {}
        Some(other) => return Err(unsupported(other)),
        None => return Err(PanoError::new(ErrKind::NotAnId, id)),
    }
    progress.stage(Stage::Meta);
    progress.tiles_done.store(0, Ordering::Relaxed);
    progress.tiles_total.store(0, Ordering::Relaxed);
    let body = net.get_text(&meta::meta_url(id), abort)?;
    let meta = meta::parse(id, &body)?;
    let grid = meta::grid(&meta, opts.zoom);

    let target = target_path(opts, &meta, index, grid.zoom, net, abort)?;
    if target.exists() {
        return Err(PanoError::new(ErrKind::Exists, target.display().to_string()));
    }

    progress.stage(Stage::Tiles);
    progress.tiles_total.store(grid.tiles(), Ordering::Relaxed);
    let tiles = fetch_tiles(&meta, &grid, opts, net, progress, abort)?;

    progress.stage(Stage::Stitching);
    progress.tiles_done.store(0, Ordering::Relaxed);
    let picture = stitch(&tiles, grid.width, grid.height, grid.cols, &progress.tiles_done)?;
    drop(tiles);
    finish(id, &meta, picture, grid.zoom, &target, opts, progress)
}

/// A reference panorama (a picture somebody uploaded): one picture from the address the search gave, not tiles. The facts
/// (place, day, author) come from the same metadata address as a classic one, asked as a reference.
fn download_reference(id: &str, address: &str, index: usize, opts: &Options, net: &Net, progress: &Progress, abort: &AtomicBool) -> Result<Saved, PanoError> {
    progress.stage(Stage::Meta);
    progress.tiles_done.store(0, Ordering::Relaxed);
    progress.tiles_total.store(0, Ordering::Relaxed);
    let body = net.get_text(&meta::meta_url(id), abort)?;
    let meta = meta::parse(id, &body)?;
    let grid = meta::grid(&meta, opts.zoom);

    let target = target_path(opts, &meta, index, grid.zoom, net, abort)?;
    if target.exists() {
        return Err(PanoError::new(ErrKind::Exists, target.display().to_string()));
    }

    progress.stage(Stage::Tiles);
    progress.tiles_total.store(1, Ordering::Relaxed);
    // `s0` is the file as it was uploaded; a smaller zoom asks for the size the metadata lists for it.
    let size = if grid.zoom == meta.max_zoom { "s0".to_owned() } else { format!("w{}-h{}", grid.width, grid.height) };
    let bytes = net.get_tile(&format!("{address}={size}"), abort)?;
    progress.tiles_done.store(1, Ordering::Relaxed);

    progress.stage(Stage::Stitching);
    let picture = image::load_from_memory(&bytes).map_err(|e| PanoError::new(ErrKind::Tiles, format!("the picture could not be read: {e}")))?.to_rgb8();
    drop(bytes);
    finish(id, &meta, picture, grid.zoom, &target, opts, progress)
}

/// The zoom the viewer looks at: wide enough to look around in, small enough to arrive in a moment.
const VIEW_ZOOM: u32 = 3;

/// What the viewer looks at: the picture (a JPEG, never written to disk) and, when known, where it was taken.
pub struct View {
    pub jpeg: Vec<u8>,
    pub place: Option<Place>,
}

/// Where a panorama stands.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub lat: f64,
    pub lng: f64,
    /// The compass direction the picture's middle looks at, in degrees clockwise from north.
    pub heading: Option<f64>,
}

/// One panorama as a single picture for the viewer: the stitched tiles of a classic id, or the picture of a reference id at
/// a size that fits.
pub fn view_image(id: &str, picture: Option<&str>, net: &Net, abort: &AtomicBool) -> Result<View, PanoError> {
    let body = net.get_text(&meta::meta_url(id), abort)?;
    let meta = meta::parse(id, &body)?;
    let grid = meta::grid(&meta, VIEW_ZOOM);
    let place = Some(Place { lat: meta.lat, lng: meta.lng, heading: Some(meta::swap_heading(meta.heading)) });
    if let Some(address) = picture {
        let jpeg = net.get_tile(&format!("{address}=w{}-h{}", grid.width, grid.height), abort)?;
        return Ok(View { jpeg, place });
    }
    match ids::kind(id) {
        Some(Kind::Classic) => {}
        Some(other) => return Err(unsupported(other)),
        None => return Err(PanoError::new(ErrKind::NotAnId, id)),
    }
    let mut opts = Options::default();
    opts.tile_delay = Delay { from: 0.0, to: 0.0 };
    opts.workers = 6;
    let progress = Progress::default();
    let tiles = fetch_tiles(&meta, &grid, &opts, net, &progress, abort)?;
    let picture = stitch(&tiles, grid.width, grid.height, grid.cols, &progress.tiles_done)?;
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82).encode_image(&picture).map_err(|e| PanoError::new(ErrKind::Encode, e.to_string()))?;
    Ok(View { jpeg: out, place })
}

/// A saved picture for the viewer: read from the file and, when wider than the viewer needs, brought down to that width (a JPEG).
pub fn view_file(path: &Path) -> Result<View, PanoError> {
    let jpeg = file_jpeg(path, 4096, 85)?;
    // A file that carries a panorama ID was written by a downloader: its direction is the north rotation. Any other
    // picture's direction is read as the EXIF standard says, the middle of the picture.
    let place = library::read(path).map(|i| {
        let heading = if i.pano_id.is_some() { i.heading.map(meta::swap_heading) } else { i.heading };
        Place { lat: i.lat, lng: i.lng, heading }
    });
    Ok(View { jpeg, place })
}

/// The width of the small pictures in the list.
const THUMB_WIDTH: u32 = 160;

/// The width of the medium pictures: the preview on a small one, and a details panel.
const PREVIEW_WIDTH: u32 = 640;

/// A small picture of a saved file, for its line in the list (a JPEG `THUMB_WIDTH` px wide).
pub fn thumb_file(path: &Path) -> Result<Vec<u8>, PanoError> {
    file_jpeg(path, THUMB_WIDTH, 75)
}

/// A medium picture of a saved file (a JPEG `PREVIEW_WIDTH` px wide).
pub fn preview_file(path: &Path) -> Result<Vec<u8>, PanoError> {
    file_jpeg(path, PREVIEW_WIDTH, 80)
}

/// A saved picture as a JPEG no wider than `max_width`.
fn file_jpeg(path: &Path, max_width: u32, quality: u8) -> Result<Vec<u8>, PanoError> {
    let read = |e: image::ImageError| PanoError::new(ErrKind::Save, e.to_string());
    shrunk_jpeg(image::open(path).map_err(read)?.into_rgb8(), max_width, quality)
}

/// A picture in memory as a JPEG no wider than `max_width`.
fn shrunk_jpeg(mut picture: RgbImage, max_width: u32, quality: u8) -> Result<Vec<u8>, PanoError> {
    if picture.width() > max_width {
        let h = (u64::from(picture.height()) * u64::from(max_width) / u64::from(picture.width())).max(1) as u32;
        // `thumbnail` averages the source pixels: several times faster than a filtered resize, and these are only looked at.
        picture = image::imageops::thumbnail(&picture, max_width, h);
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality).encode_image(&picture).map_err(|e| PanoError::new(ErrKind::Encode, e.to_string()))?;
    Ok(out)
}

/// What both kinds share once the whole picture is in hand: the width, the encoding, the tags, the file.
fn finish(id: &str, meta: &Meta, mut picture: RgbImage, zoom: u32, target: &Path, opts: &Options, progress: &Progress) -> Result<Saved, PanoError> {
    progress.stage(Stage::Encoding);
    if opts.scale_width > 0 && opts.scale_width < picture.width() {
        let h = (u64::from(picture.height()) * u64::from(opts.scale_width) / u64::from(picture.width())).max(1) as u32;
        picture = image::imageops::resize(&picture, opts.scale_width, h, image::imageops::FilterType::Triangle);
    }
    let (width, height) = picture.dimensions();
    let mut bytes = encode(&picture, opts)?;
    drop(picture);
    if opts.format == Format::Jpg {
        let facts = Facts {
            pano_id: id,
            software: env!("CARGO_PKG_VERSION"),
            lat: meta.lat,
            lng: meta.lng,
            elevation: meta.elevation,
            heading: meta.heading,
            copyright: meta.copyright.as_deref(),
            date: meta.date,
            width,
            height,
        };
        bytes = tags::tag_jpeg(bytes, &facts, &opts.tags);
    }

    progress.stage(Stage::Saving);
    save(target, &bytes, opts.sidecar.then(|| sidecar(meta, width, height, zoom)))?;
    Ok(Saved { path: target.to_path_buf(), width, height, bytes: bytes.len() as u64, lat: meta.lat, lng: meta.lng, date: meta.date })
}

/// Where one panorama is saved. With a sub-folder per city the town is asked first, before any tile is fetched.
fn target_path(opts: &Options, meta: &Meta, index: usize, zoom: u32, net: &Net, abort: &AtomicBool) -> Result<PathBuf, PanoError> {
    let town = if opts.city_folder { city::folder_at(meta.lat, meta.lng, net, abort)? } else { None };
    Ok(file_in(opts, town.as_deref(), meta, index, zoom))
}

/// The folder (with the town's sub-folder, when there is one) and the name the pattern gives.
fn file_in(opts: &Options, town: Option<&str>, meta: &Meta, index: usize, zoom: u32) -> PathBuf {
    let fields = Fields { index, pano_id: &meta.pano_id, lat: meta.lat, lng: meta.lng, elevation: meta.elevation, heading: meta.heading, zoom, date: meta.date };
    let mut path = PathBuf::from(opts.dir.trim());
    path.extend(town);
    path.push(format!("{}.{}", tokens::expand(&opts.pattern, &fields), opts.format.ext()));
    path
}

fn fetch_tiles(meta: &Meta, grid: &meta::Grid, opts: &Options, net: &Net, progress: &Progress, abort: &AtomicBool) -> Result<Vec<Vec<u8>>, PanoError> {
    let total = grid.tiles();
    let slots: Mutex<Vec<Option<Vec<u8>>>> = Mutex::new(vec![None; total]);
    let failure: Mutex<Option<PanoError>> = Mutex::new(None);
    let next = AtomicUsize::new(0);
    let workers = opts.workers.clamp(1, 8).min(total.max(1));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    if abort.load(Ordering::Relaxed) || failure.lock().unwrap().is_some() {
                        return;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= total {
                        return;
                    }
                    if i >= workers && net::sleep(Duration::from_secs_f32(net::between(opts.tile_delay.from, opts.tile_delay.to).max(0.0)), abort) {
                        return;
                    }
                    let (x, y) = ((i as u32) % grid.cols, (i as u32) / grid.cols);
                    match net.get_tile(&meta::tile_url(&meta.pano_id, grid.zoom, x, y), abort) {
                        Ok(bytes) => {
                            slots.lock().unwrap()[i] = Some(bytes);
                            progress.tiles_done.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(e) => {
                            let mut f = failure.lock().unwrap();
                            if f.is_none() {
                                *f = Some(e);
                            }
                            return;
                        }
                    }
                }
            });
        }
    });
    if let Some(e) = failure.into_inner().unwrap() {
        return Err(e);
    }
    if abort.load(Ordering::Relaxed) {
        return Err(PanoError::aborted());
    }
    slots.into_inner().unwrap().into_iter().map(|t| t.ok_or_else(|| PanoError::new(ErrKind::Tiles, "a tile is missing"))).collect()
}

/// The tiles, row by row, laid on one picture of exactly `width` by `height`. `done` counts the tiles laid.
pub fn stitch(tiles: &[Vec<u8>], width: u32, height: u32, cols: u32, done: &AtomicUsize) -> Result<RgbImage, PanoError> {
    let mut canvas = RgbImage::new(width, height);
    for (i, bytes) in tiles.iter().enumerate() {
        let tile = image::load_from_memory(bytes).map_err(|e| PanoError::new(ErrKind::Tiles, format!("tile {i} is not a picture: {e}")))?.to_rgb8();
        let (x, y) = ((i as u32 % cols) * TILE, (i as u32 / cols) * TILE);
        done.fetch_add(1, Ordering::Relaxed);
        if x >= width || y >= height {
            continue;
        }
        let (w, h) = (tile.width().min(width - x), tile.height().min(height - y));
        canvas.copy_from(&*tile.view(0, 0, w, h), x, y).map_err(|e| PanoError::new(ErrKind::Tiles, e.to_string()))?;
    }
    Ok(canvas)
}

fn encode(picture: &RgbImage, opts: &Options) -> Result<Vec<u8>, PanoError> {
    let mut out = Vec::new();
    let result = match opts.format {
        Format::Jpg => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, opts.quality.clamp(1, 100)).encode_image(picture),
        Format::Png => picture.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png),
        Format::Webp => picture.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::WebP),
    };
    result.map_err(|e| PanoError::new(ErrKind::Encode, e.to_string()))?;
    Ok(out)
}

fn sidecar(meta: &Meta, width: u32, height: u32, zoom: u32) -> String {
    serde_json::json!({
        "panoId": meta.pano_id,
        "lat": meta.lat,
        "lng": meta.lng,
        "elevation": meta.elevation,
        "northRotation": meta.heading,
        "copyright": meta.copyright,
        "date": meta.date.map(|d| serde_json::json!({ "year": d.0, "month": d.1, "day": d.2 })),
        "zoom": zoom,
        "resolution": { "width": width, "height": height },
    })
    .to_string()
}

/// Write beside the final name and rename, so a stopped or failed run never leaves half a picture under its real name.
fn save(target: &Path, bytes: &[u8], sidecar: Option<String>) -> Result<(), PanoError> {
    let fail = |e: std::io::Error| PanoError::new(ErrKind::Save, format!("{}: {e}", target.display()));
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let part = target.with_extension(format!("{}.part", target.extension().and_then(|e| e.to_str()).unwrap_or("img")));
    std::fs::write(&part, bytes).map_err(fail)?;
    if target.exists() {
        let _ = std::fs::remove_file(&part);
        return Err(PanoError::new(ErrKind::Exists, target.display().to_string()));
    }
    std::fs::rename(&part, target).map_err(fail)?;
    if let Some(text) = sidecar {
        std::fs::write(target.with_extension("metadata.json"), text).map_err(fail)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile(color: [u8; 3]) -> Vec<u8> {
        let img = RgbImage::from_pixel(TILE, TILE, image::Rgb(color));
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95).encode_image(&img).unwrap();
        out
    }

    #[test]
    fn tiles_land_in_their_places_and_the_edge_is_cut() {
        // 2 columns x 2 rows of tiles on a 700 x 600 picture: the right column and the bottom row are cut.
        let tiles = vec![tile([250, 0, 0]), tile([0, 250, 0]), tile([0, 0, 250]), tile([250, 250, 0])];
        let img = stitch(&tiles, 700, 600, 2, &AtomicUsize::new(0)).unwrap();
        assert_eq!(img.dimensions(), (700, 600));
        let near = |p: &image::Rgb<u8>, c: [u8; 3]| p.0.iter().zip(c).all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() < 12);
        assert!(near(img.get_pixel(10, 10), [250, 0, 0]));
        assert!(near(img.get_pixel(690, 10), [0, 250, 0]));
        assert!(near(img.get_pixel(10, 590), [0, 0, 250]));
        assert!(near(img.get_pixel(690, 590), [250, 250, 0]));
    }

    #[test]
    fn a_tile_that_is_not_a_picture_is_a_readable_error() {
        let e = stitch(&[b"nope".to_vec()], 512, 512, 1, &AtomicUsize::new(0)).unwrap_err();
        assert_eq!(e.kind, ErrKind::Tiles);
    }

    #[test]
    fn a_batch_needs_a_folder_and_a_pattern_that_tells_pictures_apart() {
        let mut o = Options::default();
        assert_eq!(check(&o, 1).unwrap().kind, ErrKind::Save);
        o.dir = "x".to_owned();
        assert!(check(&o, 1).is_none());
        o.pattern = "same".to_owned();
        assert!(check(&o, 1).is_none(), "one picture needs no unique token");
        assert_eq!(check(&o, 2).unwrap().kind, ErrKind::PatternNotUnique);
    }

    #[test]
    fn saving_never_leaves_a_part_file_and_refuses_to_overwrite() {
        let dir = std::env::temp_dir().join(format!("pnrd-save-{}", std::process::id()));
        let target = dir.join("a.jpg");
        save(&target, b"one", Some("{}".to_owned())).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"one");
        assert!(dir.join("a.metadata.json").exists());
        assert_eq!(save(&target, b"two", None).unwrap_err().kind, ErrKind::Exists);
        assert_eq!(std::fs::read(&target).unwrap(), b"one");
        assert!(!dir.join("a.jpg.part").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_line_that_is_no_id_is_an_outcome_not_a_crash() {
        let mut o = Options::default();
        o.dir = std::env::temp_dir().join("pnrd-never").display().to_string();
        let p = Progress::default();
        run(&["hello".to_owned(), "https://example.com/?a=b".to_owned()], &o, &p, &AtomicBool::new(false));
        let s = p.snapshot();
        assert_eq!(s.stage, Stage::Done);
        assert_eq!(s.outcomes.len(), 2);
        assert_eq!(s.outcomes[0].result.as_ref().unwrap_err().kind, ErrKind::NotAnId);
        assert_eq!(s.outcomes[1].result.as_ref().unwrap_err().kind, ErrKind::NotAnId);
    }

    /// LIVE, by hand: a real short link, opened and read (no panorama is downloaded). Set `PNRD_SHORT` to the link.
    /// `PNRD_SHORT=https://maps.app.goo.gl/… cargo test -p panorama-downloader-engine live_short -- --ignored --nocapture`
    #[test]
    #[ignore = "live: reads the network"]
    fn live_short_link_is_resolved() {
        let Ok(link) = std::env::var("PNRD_SHORT") else { return };
        let got = id_of(&link, &Net::default(), &AtomicBool::new(false));
        println!("{got:?}");
        assert!(got.is_ok());
    }

    /// Real network, one small panorama (zoom 1 = two tiles). Run by hand:
    /// `cargo test -p panorama-downloader-engine live -- --ignored --nocapture`
    /// The ID may stop existing one day; the failure then says which step broke.
    #[test]
    #[ignore]
    fn live_one_small_panorama() {
        let dir = std::env::temp_dir().join("pnrd-live");
        let _ = std::fs::remove_dir_all(&dir);
        let o = Options { dir: dir.display().to_string(), zoom: 1, sidecar: true, city_folder: true, ..Options::default() };
        let p = Progress::default();
        run(&["My-1UvpeAVsH8LPRYRmXng".to_owned()], &o, &p, &AtomicBool::new(false));
        let s = p.snapshot();
        let saved = s.outcomes[0].result.as_ref().unwrap_or_else(|e| panic!("{e:?}"));
        println!("saved {} ({}x{}, {} bytes) at {:.5},{:.5}", saved.path.display(), saved.width, saved.height, saved.bytes, saved.lat, saved.lng);
        assert_eq!((saved.width, saved.height), (832, 416));
        // In the town's own folder (the sample is in a town).
        assert_eq!(saved.path.parent().and_then(Path::parent), Some(dir.as_path()));
    }

    /// LIVE, by hand: one reference picture (somebody's uploaded photo sphere), at zoom 3. Set `PNRD_REF` to its list line,
    /// the id, a space, the picture address without its `=` part (what "Add to the list" writes):
    /// `PNRD_REF="CI… https://lh3.googleusercontent.com/…" cargo test -p panorama-downloader-engine live_one_reference -- --ignored --nocapture`
    #[test]
    #[ignore = "live: reads the network"]
    fn live_one_reference_picture() {
        let Ok(line) = std::env::var("PNRD_REF") else { return };
        let dir = std::env::temp_dir().join("pnrd-live-ref");
        let _ = std::fs::remove_dir_all(&dir);
        let o = Options { dir: dir.display().to_string(), zoom: 3, sidecar: true, ..Options::default() };
        let p = Progress::default();
        run(&[line], &o, &p, &AtomicBool::new(false));
        let s = p.snapshot();
        let saved = s.outcomes[0].result.as_ref().unwrap_or_else(|e| panic!("{e:?}"));
        println!("saved {} ({}x{}, {} bytes) at {:.5},{:.5} date {:?}", saved.path.display(), saved.width, saved.height, saved.bytes, saved.lat, saved.lng, saved.date);
        assert_eq!(saved.width, 2 * saved.height);
    }

    #[test]
    fn an_id_of_an_unsupported_kind_is_refused_before_any_request() {
        let mut o = Options::default();
        o.dir = std::env::temp_dir().join("pnrd-never").display().to_string();
        let p = Progress::default();
        run(&["F:-abc/def".to_owned()], &o, &p, &AtomicBool::new(false));
        assert_eq!(p.snapshot().outcomes[0].result.as_ref().unwrap_err().kind, ErrKind::Unsupported);
    }

    #[test]
    fn a_look_refuses_what_cannot_be_downloaded_before_any_request() {
        let net = Net::default();
        let kind = |line: &str| look(line, &net, &AtomicBool::new(false)).unwrap_err().kind;
        assert_eq!(kind("F:-abc/def"), ErrKind::Unsupported);
        assert_eq!(kind("CIHM0ogKEICAgIDE8f-rCg"), ErrKind::Unsupported, "a reference ID without its picture address");
        assert_eq!(kind("hello"), ErrKind::NotAnId);
    }

    /// LIVE: what the list shows about a classic panorama (network; run with --ignored).
    #[test]
    #[ignore = "live: reads the network"]
    fn live_look() {
        let looked = look("My-1UvpeAVsH8LPRYRmXng", &Net::new(Duration::from_secs(30)), &AtomicBool::new(false)).unwrap();
        println!("{} {:.5},{:.5} {:?}", looked.pano_id, looked.lat, looked.lng, looked.date);
        let thumb = image::load_from_memory(&looked.thumb.expect("no small picture")).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (160, 80));
        let preview = preview_line(&looked.line, &Net::new(Duration::from_secs(30)), &AtomicBool::new(false)).unwrap();
        let preview = image::load_from_memory(&preview).unwrap();
        println!("preview {}x{}", preview.width(), preview.height());
        assert!(preview.width() > 160 && preview.width() == 2 * preview.height());
    }

    #[test]
    fn view_file_brings_a_wide_picture_down() {
        let dir = std::env::temp_dir().join("pnrd-view-file-test");
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("wide.png");
        image::RgbImage::new(5000, 2500).save(&file).unwrap();
        let out = view_file(&file).unwrap();
        assert_eq!(out.place, None);
        let img = image::load_from_memory(&out.jpeg).unwrap();
        assert_eq!((img.width(), img.height()), (4096, 2048));
        assert_eq!(image::load_from_memory(&thumb_file(&file).unwrap()).unwrap().width(), 160);
        assert!(view_file(&dir.join("missing.png")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Live: the viewer's picture of a real classic panorama (network; run with --ignored).
    #[test]
    #[ignore]
    fn live_view_image() {
        let view = view_image("My-1UvpeAVsH8LPRYRmXng", None, &Net::new(Duration::from_secs(30)), &AtomicBool::new(false)).unwrap();
        assert!(view.place.is_some_and(|p| p.heading.is_some()));
        let img = image::load_from_memory(&view.jpeg).unwrap();
        assert!(img.width() >= 1664 && img.width() == img.height() * 2, "{}x{}", img.width(), img.height());
    }
}
