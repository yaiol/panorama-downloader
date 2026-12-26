//! The "Links and IDs" view: the panoramas added, each with its small picture, and their download. The header's + adds
//! what is on the clipboard, its broom removes the downloaded rows, and its Download button downloads the others.

use crate::catalog::UisIcoBrushCleaning;
use crate::i18n;
use crate::library_view::CubeButton;
use crate::links;
use crate::list::{self, Entry, Larger, Look};
use crate::view::{error_text, jpeg_address, show_in_folder};
use crate::viewer::{Pano, ViewSource};
use crate::settings::Places;
use dioxus::prelude::*;
use dioxus_free_icons::{
    Icon,
    icons::ld_icons::{LdDownload, LdFolderOpen, LdGlobe, LdMapPin, LdPlus, LdRotateCw, LdSquare, LdTrash2, LdX},
};
use engine::job::{Options, Progress, Snapshot, Stage};
use engine::net::Net;
use engine::search::Found;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// The pause between two lookups: one request or two per row, so no burst.
const LOOK_PAUSE: Duration = Duration::from_millis(300);

/// The list and its download. It lives in the app, not in the view, so both go on while another view is shown.
#[derive(Clone, Copy, PartialEq)]
pub struct ListState {
    rows: Signal<Vec<Entry>>,
    next_id: Signal<u64>,
    running: Signal<bool>,
    /// The rows of the download now running (or the last one), in its order.
    batch: Signal<Vec<u64>>,
    snap: Signal<Snapshot>,
    progress: Signal<Arc<Progress>>,
    worker: Signal<Option<std::thread::JoinHandle<()>>>,
    abort: Signal<Arc<AtomicBool>>,
    message: Signal<String>,
    /// Every picture saved since the app started.
    saved: Signal<Vec<PathBuf>>,
}

fn idle() -> Snapshot {
    Snapshot { stage: Stage::Idle, index: 0, count: 0, tiles_done: 0, tiles_total: 0, stage_secs: 0, outcomes: Vec::new() }
}

impl ListState {
    /// Call once, while the app is rendered.
    pub fn new() -> Self {
        let kept = use_hook(|| std::rc::Rc::new(links::load()));
        let state = Self {
            rows: use_signal(|| kept.to_vec()),
            next_id: use_signal(|| kept.len() as u64),
            running: use_signal(|| false),
            batch: use_signal(Vec::new),
            snap: use_signal(idle),
            progress: use_signal(|| Arc::new(Progress::default())),
            worker: use_signal(|| None),
            abort: use_signal(|| Arc::new(AtomicBool::new(false))),
            message: use_signal(String::new),
            saved: use_signal(Vec::new),
        };
        // Saved on every change, so nothing depends on the app closing cleanly.
        use_effect(move || links::save(&state.rows.read()));
        // The window reads the download on a timer; the engine never calls it back.
        use_future(move || async move {
            loop {
                tokio::time::sleep(Duration::from_millis(200)).await;
                state.watch();
            }
        });
        // One lookup at a time, in the order of the list.
        use_future(move || async move {
            loop {
                tokio::time::sleep(LOOK_PAUSE).await;
                state.look_next().await;
            }
        });
        state
    }

    /// Every row, as the list holds it now.
    pub fn entries(self) -> Vec<Entry> {
        self.rows.peek().clone()
    }

    /// Put these rows in place of the list (an import; not while a download runs). Each takes a new number, so a
    /// lookup still under way cannot answer into one of them.
    pub fn replace(mut self, mut new: Vec<Entry>) {
        let mut next = *self.next_id.peek();
        for row in &mut new {
            row.id = next;
            next += 1;
        }
        self.next_id.set(next);
        self.rows.set(new);
        self.message.set(String::new());
    }

    pub fn busy(self) -> bool {
        (self.running)()
    }

    pub fn saved(self) -> Vec<PathBuf> {
        (self.saved)()
    }

    fn watch(mut self) {
        if !*self.running.peek() {
            return;
        }
        // Asked before the snapshot: a download that has ended has all its outcomes in it.
        let ended = self.worker.peek().as_ref().is_none_or(|w| w.is_finished());
        let snap = self.progress.peek().snapshot();
        let news = list::news(&self.rows.peek(), &self.batch.peek(), &snap.outcomes);
        for (id, outcome) in news {
            if let Some(path) = list::finished(&mut self.rows.write(), id, outcome) {
                self.saved.write().push(path);
            }
        }
        self.snap.set(snap);
        if ended {
            self.running.set(false);
            self.worker.set(None);
        }
    }

    async fn look_next(mut self) {
        let next = self.rows.peek().iter().find(|r| r.look == Look::Queued).map(|r| (r.id, r.line.clone()));
        let Some((id, line)) = next else { return };
        self.set_look(id, Look::Looking);
        let answer = tokio::task::spawn_blocking(move || engine::job::look(&line, &Net::new(Duration::from_secs(30)), &AtomicBool::new(false))).await;
        let Ok(answer) = answer else { return };
        let keep = *self.running.peek() && self.batch.peek().contains(&id);
        list::looked(&mut self.rows.write(), id, answer, jpeg_address, keep);
    }

    fn set_look(mut self, id: u64, look: Look) {
        if let Some(row) = self.rows.write().iter_mut().find(|r| r.id == id) {
            row.look = look;
        }
    }

    fn add(mut self, new: Vec<Entry>) {
        let mut next = *self.next_id.peek();
        list::add(&mut self.rows.write(), &mut next, new);
        self.next_id.set(next);
    }

    /// Add what the Search view found.
    pub fn add_found(self, found: &[Found]) {
        self.add(found.iter().map(Entry::found).collect());
    }

    /// Whether the list already has this found panorama.
    pub fn has(self, found: &Found) -> bool {
        let entry = Entry::found(found);
        self.rows.read().iter().any(|r| r.same(&entry))
    }

    /// The header's +: add every panorama named in the text on the clipboard.
    fn paste(mut self, lang: &str) {
        let text = arboard::Clipboard::new().and_then(|mut c| c.get_text()).unwrap_or_default();
        let new = list::from_text(&text);
        self.message.set(if new.is_empty() { i18n::t(lang, "msgPanoListNothing") } else { String::new() });
        self.add(new);
    }

    /// Download these rows, in this order. Nothing happens while a download runs.
    fn start(mut self, ids: Vec<u64>, opts: Options, lang: &str) {
        if *self.running.peek() {
            return;
        }
        let lines: Vec<String> = ids.iter().filter_map(|id| self.rows.peek().iter().find(|r| r.id == *id).map(|r| r.line.clone())).collect();
        if lines.is_empty() {
            return;
        }
        if let Some(e) = engine::job::check(&opts, lines.len()) {
            self.message.set(error_text(lang, &e));
            return;
        }
        self.message.set(String::new());
        // An earlier failure is forgotten: the row waits again.
        for row in self.rows.write().iter_mut().filter(|r| ids.contains(&r.id)) {
            row.result = None;
        }
        let (stop, progress) = (Arc::new(AtomicBool::new(false)), Arc::new(Progress::default()));
        self.abort.set(stop.clone());
        self.progress.set(progress.clone());
        self.snap.set(idle());
        self.batch.set(ids);
        self.worker.set(Some(std::thread::spawn(move || engine::job::run(&lines, &opts, &progress, &stop))));
        self.running.set(true);
    }

    /// Whether the running download still has this row to do.
    fn pending(self, id: u64) -> bool {
        let done = self.snap.read().outcomes.len();
        (self.running)() && self.batch.read().iter().skip(done).any(|b| *b == id)
    }

    fn remove(mut self, id: u64) {
        self.rows.write().retain(|r| r.id != id);
    }

    /// Empty the list, except the rows of the running download: they stay until it is done with them.
    fn remove_all(mut self) {
        let keep: Vec<u64> = self.rows.peek().iter().map(|r| r.id).filter(|id| self.pending(*id)).collect();
        self.rows.write().retain(|r| keep.contains(&r.id));
    }

    fn remove_saved(mut self) {
        self.rows.write().retain(|r| r.saved().is_none());
    }
}

/// The header's buttons of this view: add from the clipboard, remove the downloaded rows, remove every row, then download (stop, while
/// a download runs).
#[component]
pub fn ListButtons(lang: String, list: ListState, options: Signal<Options>, places: Signal<Places>) -> Element {
    let (add, clear, clear_all) = (i18n::t(&lang, "tipPanoListAdd"), i18n::t(&lang, "tipPanoListClear"), i18n::t(&lang, "tipPanoListClearAll"));
    let any_rows = !list.rows.read().is_empty();
    let (download, stop) = (i18n::t(&lang, "btnPanoDownload"), i18n::t(&lang, "btnPanoStop"));
    let any_saved = list.rows.read().iter().any(|r| r.saved().is_some());
    let wanted: Vec<u64> = list.rows.read().iter().filter(|r| r.wanted()).map(|r| r.id).collect();
    let nothing = wanted.is_empty();
    let start = {
        let lang = lang.clone();
        move |_| list.start(wanted.clone(), places.peek().apply(options.peek().clone()), &lang)
    };
    rsx! {
        div { class: "uis-barh-grp",
            button {
                class: "uis-btn ico",
                title: "{add}",
                "aria-label": "{add}",
                onclick: move |_| list.paste(&lang),
                Icon { width: 14, height: 14, icon: LdPlus }
            }
            button {
                class: "uis-btn ico",
                title: "{clear}",
                "aria-label": "{clear}",
                disabled: !any_saved,
                onclick: move |_| list.remove_saved(),
                UisIcoBrushCleaning {}
            }
            button {
                class: "uis-btn ico",
                title: "{clear_all}",
                "aria-label": "{clear_all}",
                disabled: !any_rows,
                onclick: move |_| list.remove_all(),
                Icon { width: 14, height: 14, icon: LdTrash2 }
            }
        }
        if list.busy() {
            button {
                class: "uis-btn",
                onclick: move |_| list.abort.peek().store(true, Ordering::Relaxed),
                Icon { width: 14, height: 14, icon: LdSquare }
                "{stop}"
            }
        } else {
            button { class: "uis-btn primary", disabled: nothing, onclick: start,
                Icon { width: 14, height: 14, icon: LdDownload }
                "{download}"
            }
        }
    }
}

fn stage_text(lang: &str, stage: Stage) -> String {
    match stage {
        Stage::Idle => String::new(),
        Stage::Waiting => i18n::t(lang, "stPanoWaiting"),
        Stage::Meta => i18n::t(lang, "stPanoMeta"),
        Stage::Tiles => i18n::t(lang, "stPanoTiles"),
        Stage::Stitching => i18n::t(lang, "stPanoStitching"),
        Stage::Encoding => i18n::t(lang, "stPanoEncoding"),
        Stage::Saving => i18n::t(lang, "stPanoSaving"),
        Stage::Done => i18n::t(lang, "stPanoDone"),
        Stage::Stopped => i18n::t(lang, "stPanoStopped"),
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// What the running download says about one row.
#[derive(Clone, PartialEq)]
enum Live {
    /// Not in it.
    No,
    Queued,
    /// Being worked on: what is happening, and how far along when the steps can be counted.
    Now { text: String, percent: Option<usize> },
}

fn live(lang: &str, id: u64, running: bool, batch: &[u64], s: &Snapshot) -> Live {
    let done = s.outcomes.len();
    let Some(at) = batch.iter().position(|b| *b == id).filter(|at| running && *at >= done) else { return Live::No };
    if at != s.index || s.stage == Stage::Idle {
        return Live::Queued;
    }
    // Fetching and laying the tiles count steps; compressing is one call, so it shows the time it has taken.
    let counted = matches!(s.stage, Stage::Tiles | Stage::Stitching) && s.tiles_total > 0;
    let timed = matches!(s.stage, Stage::Stitching | Stage::Encoding | Stage::Saving) && s.stage_secs >= 2;
    let mut text = stage_text(lang, s.stage);
    if counted {
        text = format!("{text} · {} / {}", s.tiles_done, s.tiles_total);
    }
    if timed {
        text = format!("{text} · {} s", s.stage_secs);
    }
    Live::Now { text, percent: counted.then(|| (s.tiles_done * 100 / s.tiles_total).min(100)) }
}

#[component]
pub fn ListView(lang: String, list: ListState, options: Signal<Options>, places: Signal<Places>, pano: Pano) -> Element {
    let t = |key: &str| i18n::t(&lang, key);
    let running = list.busy();
    let rows = list.rows.read().clone();
    let batch = list.batch.read().clone();
    let s = list.snap.read().clone();
    let message = list.message.read().clone();
    let status = if running {
        format!("{} / {} · {}", (s.index + 1).min(s.count), s.count.max(batch.len()), stage_text(&lang, s.stage))
    } else if matches!(s.stage, Stage::Done | Stage::Stopped) {
        stage_text(&lang, s.stage)
    } else {
        String::new()
    };
    let quality = options.read().quality;

    rsx! {
        div { class: "pn-list-view",
            // The line above the list: only while it has something to say.
            if !status.is_empty() || !message.is_empty() {
                div { class: "pn-actions",
                    if !status.is_empty() {
                        span { class: "pn-status", "{status}" }
                    }
                    if !message.is_empty() {
                        span { class: "pn-problem", "{message}" }
                    }
                }
            }
            div { class: "uis-lvw-scroll pn-list",
                if rows.is_empty() {
                    p { class: "pn-list-empty", "{t(\"msgPanoListEmpty\")}" }
                }

                for row in rows {
                    ListRow {
                        key: "{row.id}",
                        lang: lang.clone(),
                        live: live(&lang, row.id, running, &batch, &s),
                        row,
                        list,
                        options,
                        places,
                        pano,
                        quality,
                    }
                }
            }
            p { class: "pn-note", "{t(\"msgPanoCopyright\")}" }
        }
    }
}

/// One panorama: its small picture, what it is, what is happening to it or became of it, and its buttons.
#[component]
fn ListRow(lang: String, row: Entry, live: Live, list: ListState, options: Signal<Options>, places: Signal<Places>, pano: Pano, quality: u8) -> Element {
    let t = |key: &str| i18n::t(&lang, key);
    // What the cube button says happened.
    let cube_note = use_signal(String::new);
    let id = row.id;
    let saved = row.saved().cloned();
    // A saved picture whose lookup gave no small picture gets one from its file, made off the UI thread.
    let from_file = saved.as_ref().filter(|_| row.thumb.is_none()).map(|s| s.path.clone());
    let made = use_resource(use_reactive!(|(from_file,)| async move {
        let path = from_file?;
        let bytes = tokio::task::spawn_blocking(move || engine::job::thumb_file(&path)).await.ok()?.ok()?;
        Some(jpeg_address(&bytes))
    }));
    let picture = row.thumb.clone().or_else(|| made.read().clone().flatten());
    // The larger picture, drawn while the pointer is on the small one. It is made the first time and then kept.
    let (mut over, mut asked) = (use_signal(|| false), use_signal(|| false));
    let wanted = asked().then(|| row.larger()).flatten();
    let larger = use_resource(use_reactive!(|(wanted,)| async move {
        match wanted? {
            Larger::Address(address) => Some(address),
            Larger::File(path) => tokio::task::spawn_blocking(move || engine::job::preview_file(&path)).await.ok()?.ok().map(|b| jpeg_address(&b)),
            Larger::Panorama(line) => {
                let ask = move || engine::job::preview_line(&line, &Net::new(Duration::from_secs(30)), &AtomicBool::new(false));
                tokio::task::spawn_blocking(ask).await.ok()?.ok().map(|b| jpeg_address(&b))
            }
        }
    }));
    // The small one stands in until the larger one is there.
    let preview = over().then(|| larger.read().clone().flatten().or_else(|| picture.clone())).flatten();
    // The download's error first: it is the newer one.
    let error = match (&row.result, &row.look) {
        (Some(Err(e)), _) => Some(error_text(&lang, e)),
        (None, Look::Failed(e)) => Some(error_text(&lang, e)),
        _ => None,
    };
    let badge = match (&live, &row.look) {
        (Live::Queued, _) => t("stPanoRowQueued"),
        (Live::Now { percent: Some(p), .. }, _) => format!("{p} %"),
        (Live::No, Look::Looking) => t("stPanoRowLooking"),
        (Live::No, Look::Queued) if saved.is_none() => t("stPanoRowQueued"),
        _ => String::new(),
    };
    let saved_line = saved.as_ref().map(|s| {
        let line = format!("{} × {} · {}", s.width, s.height, megabytes(s.bytes));
        if cube_note().is_empty() { line } else { format!("{line} · {}", cube_note()) }
    });
    let view = match (&saved, &row.look) {
        (Some(s), _) => Some(ViewSource::File(s.path.clone())),
        (None, Look::Done) => row.as_found().map(ViewSource::Found),
        _ => None,
    };
    // A failed lookup is asked again; a failed download is downloaded again, alone.
    let retry_look = saved.is_none() && matches!(row.look, Look::Failed(_));
    let retry_download = matches!(row.result, Some(Err(_)));
    let pending = list.pending(id);
    let title = row.title();

    rsx! {
        div { class: "uis-lvw-item pn-list-row",
            div { class: "uis-lvw-item-icon uis-lvw-item-cover",
                onmouseenter: move |_| {
                    asked.set(true);
                    over.set(true);
                },
                onmouseleave: move |_| over.set(false),
                if let Some(src) = picture {
                    img { src: "{src}", alt: "{t(\"tipPanoPreview\")}", draggable: false }
                } else {
                    Icon { width: 18, height: 18, icon: LdMapPin }
                }
            }
            div { class: "uis-lvw-item-body",
                div { class: "uis-lvw-item-name", title: "{title}", "{title}" }
                if let Some(sub) = row.subtitle() {
                    div { class: "uis-lvw-item-sub", "{sub}" }
                }
                if let Some(line) = saved_line {
                    div { class: "uis-lvw-item-sub", "{line}" }
                }
                if let Live::Now { text, percent } = &live {
                    div { class: "uis-lvw-item-sub", "{text}" }
                    if let Some(p) = percent {
                        div { class: "uis-lvw-item-progress", div { width: "{p}%" } }
                    }
                }
                if let Some(text) = error {
                    if live == Live::No {
                        div { class: "uis-lvw-item-sub error", "{text}" }
                    }
                }
            }
            if !badge.is_empty() {
                span { class: "uis-lvw-item-badge", "{badge}" }
            }
            if let Some(source) = view {
                button {
                    class: "uis-btn ico subtle",
                    title: "{t(\"tipPanoViewer\")}",
                    "aria-label": "{t(\"tipPanoViewer\")}",
                    onclick: move |_| pano.open(source.clone()),
                    Icon { width: 14, height: 14, icon: LdGlobe }
                }
            }
            if let Some(s) = saved {
                CubeButton { lang: lang.clone(), path: s.path.clone(), quality, note: cube_note }
                button {
                    class: "uis-btn ico subtle",
                    title: "{t(\"tipPanoShowFile\")}",
                    "aria-label": "{t(\"tipPanoShowFile\")}",
                    onclick: move |_| show_in_folder(&s.path),
                    Icon { width: 14, height: 14, icon: LdFolderOpen }
                }
            }
            if retry_look || retry_download {
                button {
                    class: "uis-btn ico subtle",
                    title: "{t(\"tipPanoListRetry\")}",
                    "aria-label": "{t(\"tipPanoListRetry\")}",
                    disabled: retry_download && !retry_look && list.busy(),
                    onclick: {
                        let lang = lang.clone();
                        move |_| {
                            if retry_look {
                                list.set_look(id, Look::Queued);
                            } else {
                                list.start(vec![id], places.peek().apply(options.peek().clone()), &lang);
                            }
                        }
                    },
                    Icon { width: 14, height: 14, icon: LdRotateCw }
                }
            }
            button {
                class: "uis-btn ico subtle",
                title: "{t(\"tipPanoListRemove\")}",
                "aria-label": "{t(\"tipPanoListRemove\")}",
                disabled: pending,
                onclick: move |_| list.remove(id),
                Icon { width: 14, height: 14, icon: LdX }
            }
            // On the right: the small pictures are on the left here.
            if let Some(src) = preview {
                img { class: "pn-preview pn-preview-right", src: "{src}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_says_where_the_running_download_has_got_to() {
        let s = Snapshot { stage: Stage::Tiles, index: 1, count: 3, tiles_done: 1, tiles_total: 4, stage_secs: 0, outcomes: Vec::new() };
        let s = Snapshot { outcomes: vec![engine::job::Outcome { input: "a".into(), pano_id: None, result: Err(engine::error::PanoError::aborted()) }], ..s };
        let batch = [10, 11, 12];
        let at = |id, running| live("en", id, running, &batch, &s);
        assert!(matches!(at(11, true), Live::Now { percent: Some(25), .. }));
        assert!(at(12, true) == Live::Queued);
        assert!(at(10, true) == Live::No, "already finished");
        assert!(at(99, true) == Live::No && at(11, false) == Live::No);
    }
}
