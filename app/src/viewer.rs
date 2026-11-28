//! The 360° viewer: one panorama as a picture to look around in, in one of four views, with a toolbar (turn by itself,
//! zoom, view, export what is on screen, small map). The engine builds the picture (`engine::job::view_image` /
//! `view_file`), the page shows it (`assets/viewer.js`, WebGL) and draws the map (`assets/map/viewer-map.js`).

use crate::catalog::{LbsDropZone, UisPopAlign, UisPopover};
use crate::i18n;
use crate::map::ensure_library;
use crate::view::error_text;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use dioxus::prelude::*;
use dioxus_free_icons::{
    Icon,
    icons::ld_icons::{LdCamera, LdCircle, LdGlobe, LdMap, LdOrbit, LdPause, LdPlay, LdRectangleHorizontal, LdView, LdX, LdZoomIn, LdZoomOut},
};
use engine::job::Place;
use engine::net::Net;
use engine::search::Found;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const VIEWER: &str = include_str!("../assets/viewer.js");
const VIEWER_MAP: &str = include_str!("../assets/map/viewer-map.js");

/// What the viewer can show: a panorama the search found (fetched for the viewer), or a picture already saved on disk.
#[derive(Clone, PartialEq)]
pub enum ViewSource {
    Found(Found),
    File(PathBuf),
}

impl ViewSource {
    fn key(&self) -> String {
        match self {
            ViewSource::Found(f) => f.pano_id.clone(),
            ViewSource::File(p) => p.display().to_string(),
        }
    }

    fn title(&self) -> String {
        match self {
            ViewSource::Found(f) => [f.date.clone(), Some(f.pano_id.clone())].into_iter().flatten().collect::<Vec<_>>().join("  ·  "),
            ViewSource::File(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        }
    }

    /// The name an exported view is offered under.
    fn export_name(&self) -> String {
        let stem = match self {
            ViewSource::Found(f) => f.pano_id.clone(),
            ViewSource::File(p) => p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        };
        format!("{stem}-view.jpg")
    }
}

/// The four ways to look at a panorama.
#[derive(Clone, Copy, PartialEq)]
enum Projection {
    Flat,
    Default,
    Planet,
    Ball,
}

impl Projection {
    const ALL: [Projection; 4] = [Projection::Flat, Projection::Default, Projection::Planet, Projection::Ball];

    /// Its name in `viewer.js`.
    fn script_name(self) -> &'static str {
        match self {
            Projection::Flat => "flat",
            Projection::Default => "default",
            Projection::Planet => "planet",
            Projection::Ball => "ball",
        }
    }

    fn label(self, lang: &str) -> String {
        match self {
            Projection::Flat => i18n::t(lang, "lblPanoViewFlat"),
            Projection::Default => i18n::t(lang, "lblPanoViewDefault"),
            Projection::Planet => i18n::t(lang, "lblPanoViewPlanet"),
            Projection::Ball => i18n::t(lang, "lblPanoViewBall"),
        }
    }

    fn icon(self) -> Element {
        match self {
            Projection::Flat => rsx! { Icon { width: 14, height: 14, icon: LdRectangleHorizontal } },
            Projection::Default => rsx! { Icon { width: 14, height: 14, icon: LdView } },
            Projection::Planet => rsx! { Icon { width: 14, height: 14, icon: LdOrbit } },
            Projection::Ball => rsx! { Icon { width: 14, height: 14, icon: LdCircle } },
        }
    }
}

/// One call on the running viewer script.
fn tell(call: &str) {
    let _ = document::eval(&format!("if (window.__pnView) window.__pnView.{call};"));
}

/// The panorama view's state: the picture it holds, and whether it is the view on screen. One for the whole app.
#[derive(Clone, Copy, PartialEq)]
pub struct Pano {
    picture: Signal<Option<ViewSource>>,
    on: Signal<bool>,
}

impl Pano {
    pub fn new() -> Self {
        Pano { picture: use_signal(|| None), on: use_signal(|| false) }
    }

    /// Is it the view on screen.
    pub fn on(self) -> bool {
        (self.on)()
    }

    /// Its header button: the view comes with the picture it last held, or empty.
    pub fn show(mut self) {
        self.on.set(true);
    }

    /// Another view is chosen; the picture is kept for the next time.
    pub fn leave(mut self) {
        self.on.set(false);
    }

    /// A picture to look at.
    pub fn open(mut self, source: ViewSource) {
        self.picture.set(Some(source));
        self.on.set(true);
    }

    /// The viewer's X: the picture is let go and the view left.
    fn close(mut self) {
        self.picture.set(None);
        self.on.set(false);
    }
}

/// The files that can be dropped on the view.
const PICTURES: [&str; 4] = [".jpg", ".jpeg", ".png", ".webp"];

/// The panorama view, drawn in the app's content area. It takes a picture file dropped on it, with or without one
/// already open. The view that was on screen before stays mounted underneath, so leaving finds it as it was left.
#[component]
pub fn PanoView(lang: String, pano: Pano) -> Element {
    let picture = (pano.picture)();
    let label = i18n::t(&lang, "empPanoDrop");
    rsx! {
        LbsDropZone {
            class: "pn-viewer",
            label: label.clone(),
            accept: PICTURES.map(str::to_owned).to_vec(),
            on_file: move |(_, path): (String, String)| pano.open(ViewSource::File(path.into())),
            // A list of at most one, so that another picture makes a new viewer: a key on a lone element is ignored.
            for source in picture.clone() {
                ViewerBody { key: "{source.key()}", lang: lang.clone(), source, pano }
            }
            if picture.is_none() {
                div { class: "pn-viewer-empty",
                    div { class: "uis-emp",
                        Icon { width: 40, height: 40, icon: LdGlobe }
                        p { class: "uis-emp-title", "{label}" }
                    }
                }
            }
        }
    }
}

#[component]
fn ViewerBody(lang: String, source: ViewSource, pano: Pano) -> Element {
    // Empty while the picture comes; a sentence when it cannot be shown.
    let mut problem = use_signal(String::new);
    let mut loaded = use_signal(|| false);
    let mut place = use_signal(|| None::<Place>);
    let mut zoom = use_signal(|| 0.0_f64);
    let mut rotating = use_signal(|| false);
    let mut projection = use_signal(|| Projection::Default);
    let mut menu = use_signal(|| false);
    let mut map_open = use_signal(|| false);
    // What exporting the view said happened.
    let mut note = use_signal(String::new);
    let stop = use_hook(|| Arc::new(AtomicBool::new(false)));
    {
        let stop = stop.clone();
        use_drop(move || stop.store(true, Ordering::Relaxed));
    }
    let (work, text_lang) = (source.clone(), lang.clone());
    let worker_stop = stop.clone();
    use_future(move || {
        let (work, lang, stop) = (work.clone(), text_lang.clone(), worker_stop.clone());
        async move {
            let from_file = matches!(work, ViewSource::File(_));
            let result = tokio::task::spawn_blocking(move || match work {
                ViewSource::Found(f) => engine::job::view_image(&f.pano_id, f.picture.as_deref(), &Net::new(Duration::from_secs(30)), &stop),
                ViewSource::File(path) => engine::job::view_file(&path),
            })
            .await;
            let view = match result {
                Ok(Ok(view)) => view,
                Ok(Err(e)) => {
                    // A file that cannot be read: the engine's own sentence is about saving, so only its reason is kept.
                    problem.set(if from_file { format!("{} ({})", i18n::t(&lang, "errPanoViewer"), e.detail) } else { error_text(&lang, &e) });
                    return;
                }
                Err(_) => {
                    problem.set(i18n::t(&lang, "errPanoViewer"));
                    return;
                }
            };
            place.set(view.place);
            let address = format!("data:image/jpeg;base64,{}", STANDARD.encode(view.jpeg));
            let heading = view.place.and_then(|p| p.heading).map_or_else(|| "null".to_owned(), |h| h.to_string());
            // The picture is written into the script: a message that big from Rust to a script is never delivered.
            let mut page = document::eval(&format!("const pictureAddress = \"{address}\";\nconst centreHeading = {heading};\n{VIEWER}"));
            loaded.set(true);
            while let Ok(message) = page.recv::<Value>().await {
                if message.get("error").is_some() {
                    loaded.set(false);
                    problem.set(i18n::t(&lang, "errPanoViewer"));
                } else if let Some(z) = message.get("zoom").and_then(Value::as_f64) {
                    zoom.set(z);
                }
            }
        }
    });

    // The small map is made when its box appears; its script lets go of it when the box is gone.
    use_effect(move || {
        let Some(at) = place().filter(|_| map_open()) else { return };
        spawn(async move {
            ensure_library().await;
            let _ = document::eval(&format!("const at = [{}, {}];\n{VIEWER_MAP}", at.lat, at.lng)).await;
        });
    });

    let export = {
        let (name, lang) = (source.export_name(), lang.clone());
        move |_| {
            let (name, lang, window) = (name.clone(), lang.clone(), dioxus::desktop::window());
            note.set(String::new());
            spawn(async move {
                // The view as it is at the click, taken before the file dialog is up.
                let shot = document::eval("return window.__pnView.snapshot();").join::<String>().await;
                let bytes = shot.ok().and_then(|address| address.split_once(',').and_then(|(_, data)| STANDARD.decode(data).ok()));
                let Some(bytes) = bytes else {
                    note.set(i18n::t(&lang, "errPanoEncode"));
                    return;
                };
                let dialog = rfd::AsyncFileDialog::new().set_parent(&window.window).set_file_name(name).add_filter("JPEG", &["jpg", "jpeg"]);
                if let Some(file) = dialog.save_file().await {
                    let saved = std::fs::write(file.path(), bytes);
                    note.set(match saved {
                        Ok(()) => i18n::t(&lang, "msgPanoViewSaved"),
                        Err(e) => format!("{} ({e})", i18n::t(&lang, "errPanoSave")),
                    });
                }
            });
        }
    };

    let t = |key: &str| i18n::t(&lang, key);
    let title = source.title();
    let slider = (zoom() * 1000.0).round() as i64;
    let (rotate_tip, zoom_out, zoom_in, zoom_name, view_tip) =
        (t("tipPanoViewRotate"), t("tipPanoViewZoomOut"), t("tipPanoViewZoomIn"), t("lblPanoViewZoom"), t("tipPanoViewMode"));
    rsx! {
        div { class: "pn-viewer-bar",
            span { class: "pn-viewer-title", "{title}" }
            if loaded() {
                span { class: "pn-viewer-hint", "{t(\"msgPanoViewerHint\")}" }
            }
            button {
                class: "uis-btn ico subtle",
                title: "{t(\"btnNewsClose\")}",
                "aria-label": "{t(\"btnNewsClose\")}",
                onclick: move |_| pano.close(),
                Icon { width: 14, height: 14, icon: LdX }
            }
        }
        div { class: "pn-viewer-stage",
            canvas { id: "pn-viewer-canvas", class: "pn-viewer-canvas" }
            if !loaded() {
                div { class: if problem().is_empty() { "pn-viewer-note" } else { "pn-viewer-note pn-problem" },
                    if problem().is_empty() { "{t(\"msgPanoViewerLoading\")}" } else { "{problem}" }
                }
            }
            if loaded() && map_open() {
                if let Some(at) = place() {
                    div { class: "pn-viewer-place",
                        div { id: "pn-viewer-map", class: "pn-viewer-map" }
                        div { class: "pn-viewer-place-line",
                            span { "{at.lat:.6}, {at.lng:.6}" }
                            button {
                                class: "pn-viewer-link",
                                onclick: move |_| {
                                    let _ = open::that(format!("https://www.google.com/maps/search/?api=1&query={:.6},{:.6}", at.lat, at.lng));
                                },
                                "{t(\"btnPanoViewMaps\")}"
                            }
                        }
                    }
                }
            }
        }
        if loaded() {
            div { class: "pn-viewer-tools",
                button {
                    class: if rotating() { "uis-btn ico subtle active" } else { "uis-btn ico subtle" },
                    title: "{rotate_tip}",
                    "aria-label": "{rotate_tip}",
                    "aria-pressed": "{rotating()}",
                    onclick: move |_| {
                        let on = !rotating();
                        rotating.set(on);
                        tell(&format!("rotate({on})"));
                    },
                    if rotating() {
                        Icon { width: 14, height: 14, icon: LdPause }
                    } else {
                        Icon { width: 14, height: 14, icon: LdPlay }
                    }
                }
                button {
                    class: "uis-btn ico subtle",
                    title: "{zoom_out}",
                    "aria-label": "{zoom_out}",
                    onclick: move |_| tell("zoomBy(-0.1)"),
                    Icon { width: 14, height: 14, icon: LdZoomOut }
                }
                input {
                    r#type: "range",
                    class: "uis-sld pn-viewer-zoom",
                    min: "0",
                    max: "1000",
                    "aria-label": "{zoom_name}",
                    value: "{slider}",
                    oninput: move |e| {
                        if let Ok(v) = e.value().parse::<f64>() {
                            tell(&format!("zoom({})", v / 1000.0));
                        }
                    },
                }
                button {
                    class: "uis-btn ico subtle",
                    title: "{zoom_in}",
                    "aria-label": "{zoom_in}",
                    onclick: move |_| tell("zoomBy(0.1)"),
                    Icon { width: 14, height: 14, icon: LdZoomIn }
                }
                button {
                    id: "pn-viewer-views",
                    class: if menu() { "uis-btn subtle active" } else { "uis-btn subtle" },
                    title: "{view_tip}",
                    "aria-haspopup": "true",
                    onclick: move |_| menu.toggle(),
                    {projection().icon()}
                    "{projection().label(&lang)}"
                }
                UisPopover { anchor_id: "pn-viewer-views", open: menu(), on_close: move |_| menu.set(false), align: UisPopAlign::Left,
                    for p in Projection::ALL {
                        button {
                            key: "{p.script_name()}-{projection() == p}",
                            r#type: "button",
                            class: if projection() == p { "uis-pop-item active" } else { "uis-pop-item" },
                            onclick: move |_| {
                                menu.set(false);
                                projection.set(p);
                                tell(&format!("projection('{}')", p.script_name()));
                            },
                            {p.icon()}
                            span { "{p.label(&lang)}" }
                        }
                    }
                }
                span { class: "uis-bar-spacer" }
                if !note().is_empty() {
                    span { class: "pn-viewer-hint", "{note}" }
                }
                button { class: "uis-btn subtle", onclick: export,
                    Icon { width: 14, height: 14, icon: LdCamera }
                    "{t(\"btnPanoViewExport\")}"
                }
                if place().is_some() {
                    button {
                        class: if map_open() { "uis-btn subtle active" } else { "uis-btn subtle" },
                        "aria-pressed": "{map_open()}",
                        onclick: move |_| map_open.toggle(),
                        Icon { width: 14, height: 14, icon: LdMap }
                        "{t(\"lblPanoTabMap\")}"
                    }
                }
            }
        }
    }
}
