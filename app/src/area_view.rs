//! The area tab: draw an area on the map, choose how thick the search is, search, and send what was found to the list.

use crate::google;
use crate::i18n;
use crate::icons::{FileIcon, GOOGLE_SIGN_IN, GOOGLE_SIGN_OUT};
use crate::catalog::UisNum;
use crate::list_view::ListState;
use crate::map::{AreaMap, Streets};
use crate::settings::SearchDensity;
use crate::viewer::{Pano, ViewSource};
use crate::view::error_text;
use dioxus::prelude::*;
use dioxus_free_icons::{
    Icon,
    icons::ld_icons::{LdCheck, LdGlobe, LdListPlus, LdMap, LdMapPin, LdPersonStanding, LdSearch, LdSquare, LdX},
};
use engine::account;
use engine::area::{Area, AreaError, Density, Point};
use engine::net::Net;
use engine::search::{self, Found, SearchOptions, SearchProgress, SearchSnapshot};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Seconds to wait before each request: the search is one request per place, so it is the gentlest it can reasonably be.
const SEARCH_DELAY: (f32, f32) = (0.4, 0.8);

/// How long each of the two requests for the account's picture may take.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(15);

/// Everything the tab holds. It lives in the app, not in the tab: switching tabs loses nothing, a search goes on, and
/// the header's button reaches it.
#[derive(Clone)]
pub struct AreaState {
    corners: Signal<Vec<Point>>,
    /// The points are an open path (searched along a strip) instead of a closed polygon.
    path: Signal<bool>,
    /// For a path that follows the streets: its route. The points are then only where it passes.
    streets: Signal<Option<Streets>>,
    /// The strip's width in metres, for a path.
    width: Signal<f64>,
    density: Signal<Density>,
    /// "Custom": the distance between search points is typed in metres instead of coming from a density.
    custom: Signal<bool>,
    distance: Signal<f64>,
    outside: Signal<bool>,
    /// Show only what Google took itself, hiding the pictures people uploaded.
    show_google: Signal<bool>,
    show_user: Signal<bool>,
    snap: Signal<SearchSnapshot>,
    running: Signal<bool>,
    message: Signal<String>,
    abort: Signal<Arc<AtomicBool>>,
    /// A search asked for and not started yet.
    pending: Signal<Option<(Area, SearchOptions)>>,
    /// The rows the user dropped from the results.
    hidden: Signal<Vec<String>>,
    /// The downloadable rows whose box the user ticked: "Add N" adds them. None is ticked at first.
    picked: Signal<Vec<String>>,
    /// Whether a Google account is signed in.
    signed: Signal<bool>,
    /// The signed-in account's picture (a `data:` address), once it has been had.
    picture: Signal<Option<String>>,
}

// The tab is redrawn whenever its parent is: a prop that never says "same" is the simple, correct choice here.
impl PartialEq for AreaState {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

impl AreaState {
    /// Call once, while the view is rendered. `chosen` is the density as it was last left.
    pub fn new(chosen: SearchDensity) -> Self {
        let state = Self {
            corners: use_signal(Vec::new),
            path: use_signal(|| false),
            streets: use_signal(|| None),
            width: use_signal(|| 40.0),
            density: use_signal(move || chosen.density),
            custom: use_signal(move || chosen.custom),
            distance: use_signal(move || chosen.distance_m),
            outside: use_signal(|| false),
            show_google: use_signal(|| true),
            show_user: use_signal(|| true),
            snap: use_signal(|| SearchSnapshot { done: 0, total: 0, found: Vec::new(), stopped_by: None, running: false }),
            running: use_signal(|| false),
            message: use_signal(String::new),
            abort: use_signal(|| Arc::new(AtomicBool::new(false))),
            pending: use_signal(|| None),
            hidden: use_signal(Vec::new),
            picked: use_signal(Vec::new),
            signed: use_signal(google::signed_in),
            picture: use_signal(|| None),
        };
        // The sign-in happens in another window, so the answer is read again every couple of seconds. The account's
        // picture is asked for once per sign-in (and once per launch): without one, the button keeps the Google mark.
        let (mut signed, mut picture) = (state.signed, state.picture);
        use_future(move || async move {
            let mut asked = false;
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let now = google::signed_in();
                if now != *signed.peek() {
                    signed.set(now);
                }
                if !now {
                    asked = false;
                    if picture.peek().is_some() {
                        picture.set(None);
                    }
                } else if !asked {
                    asked = true;
                    let Some(cookie) = google::account_cookie_header() else { continue };
                    let found = tokio::task::spawn_blocking(move || account::picture(&Net::new(PICTURE_TIMEOUT), &cookie));
                    let found = found.await.ok().flatten();
                    // Signed out while it was asked: it is not wanted any more.
                    if *signed.peek() {
                        picture.set(found);
                    }
                }
            }
        });
        // The window reads the search on a timer; the search never calls it back. It is started from here too, so that it
        // belongs to the app: a task of the view, or of its header button, would be dropped with it on a view change.
        let progress = use_hook(|| Arc::new(SearchProgress::default()));
        let (mut snap, mut running, mut pending, abort) = (state.snap, state.running, state.pending, state.abort);
        use_future(move || {
            let progress = progress.clone();
            async move {
                let mut worker = None::<tokio::task::JoinHandle<()>>;
                loop {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    let asked = if pending.peek().is_some() { pending.write().take() } else { None };
                    if let Some((area, opts)) = asked {
                        // ⚠ read here, not in the click handler: the web engine does not answer a cookie question asked from inside its own callback
                        let cookie = google::cookie_header();
                        let (progress, stop) = (progress.clone(), abort.peek().clone());
                        worker = Some(tokio::task::spawn_blocking(move || {
                            let net = Net::new(Duration::from_secs(30)).with_cookie(cookie);
                            search::run(&area, &opts, &net, &progress, &stop);
                        }));
                    }
                    // Asked before the snapshot: a search that has ended has all it found in it.
                    let Some(ended) = worker.as_ref().map(|w| w.is_finished()) else { continue };
                    snap.set(progress.snapshot());
                    if ended {
                        worker = None;
                        running.set(false);
                    }
                }
            }
        });
        state
    }

    /// The density as it is chosen now, to be kept for the next launch.
    pub fn chosen_density(&self) -> SearchDensity {
        SearchDensity { density: (self.density)(), custom: (self.custom)(), distance_m: (self.distance)() }
    }

    /// Choose the density, as an import does.
    pub fn choose_density(&self, chosen: SearchDensity) {
        let (mut density, mut custom, mut distance) = (self.density, self.custom, self.distance);
        density.set(chosen.density);
        custom.set(chosen.custom);
        distance.set(chosen.distance_m);
    }

    /// Search the drawn area. Nothing happens while a search runs.
    fn start(mut self, lang: &str) {
        if *self.running.peek() {
            return;
        }
        let area = match drawn_area(self.corners.peek().clone(), *self.path.peek(), self.streets.peek().clone(), *self.width.peek()) {
            Ok(a) => a,
            Err(e) => {
                self.message.set(area_error_text(lang, e));
                return;
            }
        };
        let step = if *self.custom.peek() { self.distance.peek().max(1.0) } else { area.step_for(*self.density.peek()) };
        if area.grid(step).is_err() {
            self.message.set(i18n::t(lang, "errPanoAreaTooMany"));
            return;
        }
        self.message.set(String::new());
        self.hidden.set(Vec::new());
        self.picked.set(Vec::new());
        let opts = SearchOptions { step_m: step, keep_outside: *self.outside.peek(), delay: SEARCH_DELAY };
        self.abort.set(Arc::new(AtomicBool::new(false)));
        self.pending.set(Some((area, opts)));
        self.running.set(true);
    }
}

/// The header's button of this view: search the drawn area (stop, while a search runs).
#[component]
pub fn SearchButton(lang: String, state: AreaState) -> Element {
    let (search, stop) = (i18n::t(&lang, "btnPanoAreaSearch"), i18n::t(&lang, "btnPanoStop"));
    let ready = drawn_area((state.corners)(), (state.path)(), (state.streets)(), (state.width)()).is_ok();
    let abort = state.abort;
    rsx! {
        if (state.running)() {
            button {
                class: "uis-btn",
                onclick: move |_| abort.peek().store(true, Ordering::Relaxed),
                Icon { width: 14, height: 14, icon: LdSquare }
                "{stop}"
            }
        } else {
            button { class: "uis-btn primary", disabled: !ready, onclick: move |_| state.clone().start(&lang),
                Icon { width: 14, height: 14, icon: LdSearch }
                "{search}"
            }
        }
    }
}

/// The header's Google account button, there on every view: it signs in, or signs out once signed in, and then shows
/// the account's picture. Nothing where the platform has no sign-in window.
#[component]
pub fn AccountButton(lang: String, state: AreaState) -> Element {
    if !google::AVAILABLE {
        return rsx! {};
    }
    let t = |key: &str| i18n::t(&lang, key);
    let mut signed = state.signed;
    let (status, action) = if signed() { (t("stPanoSignedIn"), t("btnPanoSignOut")) } else { (t("stPanoSignedOut"), t("btnPanoSignIn")) };
    let tip = format!("{}: {status}\n{action}", t("lblPanoGoogle"));
    let title = t("ttlPanoSignIn");
    rsx! {
        button {
            class: "uis-btn ico",
            title: "{tip}",
            "aria-label": "{tip}",
            onclick: move |_| {
                if *signed.peek() {
                    // ⚠ in a task, not here: the web engine does not answer a cookie question asked from inside its own callback
                    spawn(async move {
                        google::sign_out();
                        signed.set(false);
                    });
                } else {
                    google::open_window(&title);
                }
            },
            if let Some(address) = (state.picture)().filter(|_| signed()) {
                img { class: "pn-account", src: "{address}", alt: "" }
            } else {
                FileIcon { svg: if signed() { GOOGLE_SIGN_OUT } else { GOOGLE_SIGN_IN } }
            }
        }
    }
}

fn area_error_text(lang: &str, e: AreaError) -> String {
    match e {
        AreaError::TooFewCorners | AreaError::BadCoordinate => i18n::t(lang, "errPanoAreaCorners"),
        AreaError::TooFewPoints => i18n::t(lang, "errPanoAreaPathPoints"),
        AreaError::TooSmall => i18n::t(lang, "errPanoAreaTooSmall"),
        AreaError::TooLarge => i18n::t(lang, "errPanoAreaTooLarge"),
        AreaError::BadStep | AreaError::TooManyPoints => i18n::t(lang, "errPanoAreaTooMany"),
    }
}

/// What the drawn points come to: a polygon, a path, or a path along the streets (nothing to search until its route is there).
fn drawn_area(corners: Vec<Point>, path: bool, streets: Option<Streets>, width: f64) -> Result<Area, AreaError> {
    match streets {
        Some(Streets::Line(line)) => Area::path(line, width),
        Some(_) => Err(AreaError::TooFewPoints),
        None if path => Area::path(corners, width),
        None => Area::new(corners),
    }
}

fn density_value(d: Density) -> &'static str {
    match d {
        Density::Low => "low",
        Density::Medium => "medium",
        Density::High => "high",
    }
}

/// One found panorama: its small picture (a larger one while the pointer is on it), day, place and id, and the buttons to
/// add it to the list, look at it (360°, Street View, the map) or drop it.
#[component]
fn FoundRow(lang: String, f: Found, list: ListState, preview: Signal<Option<Found>>, pano: Pano, hidden: Signal<Vec<String>>, picked: Signal<Vec<String>>) -> Element {
    let t = |key: &str| i18n::t(&lang, key);
    let place = f.at.map(|p| format!("{:.6}, {:.6}", p.lat, p.lng));
    let title = [f.date.clone(), place].into_iter().flatten().collect::<Vec<_>>().join("  ·  ");
    let sub = if f.downloadable { f.pano_id.clone() } else { format!("{}  ·  {}", f.pano_id, t("lblPanoNotDownloadable")) };
    let view_url = format!("https://www.google.com/maps/@?api=1&map_action=pano&pano={}", f.pano_id);
    let map_url = f.at.map(|p| format!("https://www.google.com/maps/search/?api=1&query={:.6},{:.6}", p.lat, p.lng));
    let (shown, gone, mine, to_view) = (f.clone(), f.pano_id.clone(), f.pano_id.clone(), f.clone());
    let ticked = picked.read().contains(&f.pano_id);
    let listed = list.has(&f);
    let to_add = f.clone();
    let add_tip = if listed { t("tipPanoRowAdded") } else { t("tipPanoRowAdd") };
    rsx! {
        div { class: if f.downloadable { "pn-row ok" } else { "pn-row" },
            if f.downloadable {
                input {
                    r#type: "checkbox",
                    class: "uis-chk-box",
                    checked: ticked,
                    onchange: move |e| {
                        let mut list = picked.write();
                        list.retain(|id| id != &mine);
                        if e.checked() {
                            list.push(mine.clone());
                        }
                    },
                }
            }
            if let Some(src) = f.thumb.clone() {
                img {
                    class: "pn-row-thumb",
                    src: "{src}",
                    loading: "lazy",
                    alt: "{t(\"tipPanoPreview\")}",
                    onmouseenter: move |_| preview.set(Some(shown.clone())),
                    onmouseleave: move |_| preview.set(None),
                }
            } else {
                span { class: "pn-row-icon", Icon { width: 16, height: 16, icon: LdMapPin } }
            }
            div { class: "pn-row-text",
                div { class: "pn-row-title", "{title}" }
                div { class: "pn-row-sub", "{sub}" }
            }
            if f.downloadable {
                button {
                    class: "pn-row-btn",
                    title: "{add_tip}",
                    "aria-label": "{add_tip}",
                    disabled: listed,
                    onclick: move |_| list.add_found(std::slice::from_ref(&to_add)),
                    if listed {
                        Icon { width: 16, height: 16, icon: LdCheck }
                    } else {
                        Icon { width: 16, height: 16, icon: LdListPlus }
                    }
                }
                button {
                    class: "pn-row-btn",
                    title: "{t(\"tipPanoViewer\")}",
                    onclick: move |_| {
                        preview.set(None);
                        pano.open(ViewSource::Found(to_view.clone()));
                    },
                    Icon { width: 16, height: 16, icon: LdGlobe }
                }
            }
            button {
                class: "pn-row-btn",
                title: "{t(\"tipPanoOpenView\")}",
                onclick: move |_| {
                    let _ = open::that(&view_url);
                },
                Icon { width: 16, height: 16, icon: LdPersonStanding }
            }
            if let Some(url) = map_url {
                button {
                    class: "pn-row-btn",
                    title: "{t(\"tipPanoOpenMap\")}",
                    onclick: move |_| {
                        let _ = open::that(&url);
                    },
                    Icon { width: 16, height: 16, icon: LdMap }
                }
            }
            button {
                class: "pn-row-btn",
                title: "{t(\"tipPanoRowRemove\")}",
                onclick: move |_| {
                    preview.set(None);
                    hidden.write().push(gone.clone());
                },
                Icon { width: 16, height: 16, icon: LdX }
            }
        }
    }
}

#[component]
pub fn AreaView(lang: String, state: AreaState, list: ListState, pano: Pano, on_added: EventHandler<()>) -> Element {
    let AreaState { corners, path, streets, mut width, mut density, mut custom, mut distance, mut outside, mut show_google, mut show_user, snap, running, message, hidden, mut picked, signed, .. } = state;
    let t = |key: &str| i18n::t(&lang, key);
    let busy = running();
    let s = snap();
    // The row whose preview is open.
    let preview = use_signal(|| None::<Found>);
    let rows: Vec<Found> = s.found.iter().filter(|f| !hidden.read().contains(&f.pano_id) && (if f.by_google() { show_google() } else { show_user() })).cloned().collect();

    // What the drawn area comes to, or why it is not an area yet.
    let area = drawn_area(corners(), path(), streets(), width());
    // A route that is on its way, or was not found, is said instead of what the points come to.
    let (finding, no_route) = (matches!(*streets.read(), Some(Streets::Finding)), matches!(*streets.read(), Some(Streets::Failed)));
    let (estimate, too_many) = match &area {
        _ if finding => (t("stPanoAreaRouting"), false),
        _ if no_route => (String::new(), false),
        Ok(a) => {
            let step = if custom() { distance().max(1.0) } else { a.step_for(density()) };
            // The places the search will really ask, counted on the grid itself (the box-based estimate is only for a grid too big to build).
            let n = a.grid(step).map_or_else(|_| a.estimated_points(step), |g| g.len());
            let km = a.area_m2() / 1.0e6;
            let km2 = if km < 0.1 { format!("{km:.3}") } else { format!("{km:.2}") };
            (t("msgPanoAreaEstimate").replace("{n}", &n.to_string()).replace("{km}", &km2), n > 500)
        }
        Err(AreaError::TooFewCorners | AreaError::TooFewPoints) if corners().is_empty() => (String::new(), false),
        Err(e) => (area_error_text(&lang, *e), false),
    };

    // What "Add N" adds, and the N: the ticked results on screen. A result the Show chips hide is not added.
    let ticked: Vec<Found> = rows.iter().filter(|f| f.downloadable && picked.read().contains(&f.pano_id)).cloned().collect();
    let addable = ticked.len();
    let add = move |_| {
        list.add_found(&ticked);
        on_added.call(());
    };

    // That row follows what the search found, not what the Show tags leave on screen: hiding both kinds must not take away
    // the tags that bring them back.
    let any_found = s.found.iter().any(|f| !hidden.read().contains(&f.pano_id));
    let any_downloadable = s.found.iter().any(|f| f.downloadable && !hidden.read().contains(&f.pano_id));

    let pct = if s.total > 0 { (s.done * 100 / s.total).min(100) } else { 0 };
    let found = rows.len();
    let downloadable = rows.iter().filter(|f| f.downloadable).count();
    let density_now = density_value(density());
    let add_label = t("btnPanoAreaAdd").replace("{n}", &addable.to_string());
    let status_label = if busy {
        t("stPanoAreaSearching")
    } else if downloadable < found {
        t("msgPanoAreaFoundSome").replace("{n}", &found.to_string()).replace("{d}", &downloadable.to_string())
    } else {
        t("msgPanoAreaFound").replace("{n}", &found.to_string())
    };

    rsx! {
        div { class: "pn-area",
            // Two panels side by side: the map on the left, everything else on the right.
            div { class: "pn-area-left",
                AreaMap { lang: lang.clone(), corners, path, streets, width }
            }
            div { class: "pn-area-right",
            div { class: "pn-area-row",
                div { class: "pn-area-field",
                    span { "{t(\"lblPanoAreaDensity\")}" }
                    div { class: "uis-barh-grp",
                        for (key, label, value) in [("low", t("optPanoAreaLow"), Density::Low), ("medium", t("optPanoAreaMedium"), Density::Medium), ("high", t("optPanoAreaHigh"), Density::High)] {
                            button {
                                key: "{key}",
                                class: if !custom() && density_now == key { "uis-btn active" } else { "uis-btn" },
                                disabled: busy,
                                "aria-pressed": "{!custom() && density_now == key}",
                                onclick: move |_| {
                                    custom.set(false);
                                    density.set(value);
                                },
                                "{label}"
                            }
                        }
                        button {
                            class: if custom() { "uis-btn active" } else { "uis-btn" },
                            disabled: busy,
                            "aria-pressed": "{custom()}",
                            onclick: move |_| custom.set(true),
                            "{t(\"optPanoAreaCustom\")}"
                        }
                    }
                }
                label { class: "uis-chk-lbl",
                    input {
                        r#type: "checkbox",
                        class: "uis-chk-box",
                        disabled: busy,
                        checked: outside(),
                        onchange: move |e| outside.set(e.checked()),
                    }
                    span { "{t(\"lblPanoAreaOutside\")}" }
                }
            }
            if google::AVAILABLE && !signed() {
                div { class: "pn-note", "{t(\"msgPanoSignInNote\")}" }
            }
            if path() {
                div { class: "pn-area-row",
                    span { "{t(\"lblPanoPathWidth\")}" }
                    UisNum {
                        value: Some(width()),
                        min: Some(5.0),
                        max: Some(2000.0),
                        step: 5.0,
                        width: "84px",
                        disabled: busy,
                        on_change: move |v: Option<f64>| {
                            if let Some(v) = v {
                                width.set(v.round().clamp(5.0, 2000.0));
                            }
                        },
                    }
                    span { class: "pn-area-estimate", "{t(\"lblPanoAreaMetersShort\")}" }
                }
            }
            if custom() {
                div { class: "pn-area-row",
                    span { "{t(\"lblPanoAreaDistance\")}" }
                    UisNum {
                        value: Some(distance()),
                        min: Some(5.0),
                        max: Some(5000.0),
                        step: 5.0,
                        width: "84px",
                        disabled: busy,
                        on_change: move |v: Option<f64>| {
                            if let Some(v) = v {
                                distance.set(v.round().clamp(5.0, 5000.0));
                            }
                        },
                    }
                    span { class: "pn-area-estimate", "{t(\"lblPanoAreaMeters\")}" }
                }
            }
            if !estimate.is_empty() {
                div { class: "pn-area-estimate", "{estimate}" }
            }
            if no_route {
                div { class: "pn-area-estimate pn-problem", "{t(\"errPanoAreaRoute\")}" }
            }
            if too_many {
                div { class: "pn-area-estimate pn-problem", "{t(\"msgPanoAreaMany\")}" }
            }
            // The buttons and the Show tags for what was found, and what stopped a search from starting: only while there is one or the other.
            if any_found || !message().is_empty() {
                div { class: "pn-actions",
                    if !busy && any_downloadable {
                        button { class: "uis-btn", disabled: addable == 0, onclick: add,
                            Icon { width: 14, height: 14, icon: LdListPlus }
                            "{add_label}"
                        }
                        button { class: "uis-btn", onclick: {
                                let all: Vec<String> = rows.iter().filter(|f| f.downloadable).map(|f| f.pano_id.clone()).collect();
                                move |_| picked.set(all.clone())
                            },
                            "{t(\"btnPanoSelectAll\")}"
                        }
                        button {
                            class: "uis-btn",
                            onclick: move |_| picked.set(Vec::new()),
                            "{t(\"btnPanoSelectNone\")}"
                        }
                    }
                    if any_found {
                        // No caption on screen: the two tags say it. The words stay as the group's name for a screen reader.
                        div { class: "pn-area-field", role: "group", "aria-label": "{t(\"lblPanoAreaShow\")}",
                            button {
                                class: if show_google() { "uis-chp on" } else { "uis-chp" },
                                onclick: move |_| show_google.set(!show_google()),
                                "{t(\"optPanoAreaGoogle\")}"
                            }
                            button {
                                class: if show_user() { "uis-chp on" } else { "uis-chp" },
                                onclick: move |_| show_user.set(!show_user()),
                                "{t(\"optPanoAreaUser\")}"
                            }
                        }
                    }
                    if !message().is_empty() {
                        span { class: "pn-problem", "{message}" }
                    }
                }
            }
            if busy || s.total > 0 {
                div { class: "pn-status",
                    span {
                        "{status_label}"
                    }
                    span { class: "pn-count", "{s.done} / {s.total}" }
                }
                if busy {
                    div { class: "pn-bar",
                        div { class: "pn-bar-fill", width: "{pct}%" }
                    }
                }
                if let (false, Some(e)) = (busy, s.stopped_by.as_ref()) {
                    div { class: "pn-problem", "{error_text(&lang, e)}" }
                }
            }
            if !rows.is_empty() {
                div { class: "pn-found",
                    for f in rows.iter() {
                        FoundRow { key: "{f.pano_id}", lang: lang.clone(), f: f.clone(), list, preview, pano, hidden, picked }
                    }
                }
            }
            }
            if let Some(f) = preview() {
                if let Some(src) = f.thumb {
                    img { class: "pn-preview", src: "{search::bigger_thumb(&src)}" }
                }
            }
        }
    }
}
