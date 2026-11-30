//! The Map tab: the panoramas already on disk (a folder, or what the last batch saved) as points on a map, and the details of the
//! one picked. The engine reads the pictures (`engine::library`), the page draws the map (`assets/map/library-map.js`).

use crate::i18n;
use crate::map::ensure_library;
use crate::view::{jpeg_address, show_in_folder};
use crate::viewer::{Pano, ViewSource};
use crate::settings::{self, Places};
use dioxus::prelude::*;
use dioxus_free_icons::{
    Icon,
    icons::ld_icons::{LdBox, LdChevronLeft, LdChevronRight, LdExternalLink, LdFolderOpen, LdGlobe, LdMapPin, LdX},
};
use engine::job::Options;
use engine::library::Item;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

const LIBRARY_MAP: &str = include_str!("../assets/map/library-map.js");

#[derive(Clone, Copy, PartialEq)]
enum Source {
    Batch,
    Folder,
}

/// What the Map view reads. Held by the app, not the view: the header's folder button sets it.
#[derive(Clone, Copy, PartialEq)]
pub struct LibraryState {
    source: Signal<Source>,
    /// The folder chosen this session; until then, the download folder.
    chosen: Signal<Option<String>>,
}

impl LibraryState {
    pub fn new() -> Self {
        LibraryState { source: use_signal(|| Source::Folder), chosen: use_signal(|| None) }
    }

    fn folder(self, places: Signal<Places>) -> String {
        (self.chosen)().unwrap_or_else(|| settings::folder_of(&places.read().current()).display().to_string())
    }
}

/// The header's button that picks the folder the Map view shows.
#[component]
pub fn SelectFolderButton(lang: String, places: Signal<Places>, state: LibraryState) -> Element {
    let LibraryState { mut source, mut chosen } = state;
    rsx! {
        button {
            class: "uis-btn",
            onclick: move |_| {
                let window = dioxus::desktop::window();
                let start = chosen.peek().clone().unwrap_or_else(|| settings::folder_of(&places.peek().current()).display().to_string());
                spawn(async move {
                    let mut dialog = rfd::AsyncFileDialog::new().set_parent(&window.window);
                    if std::path::Path::new(&start).is_dir() {
                        dialog = dialog.set_directory(&start);
                    }
                    if let Some(dir) = dialog.pick_folder().await {
                        chosen.set(Some(dir.path().display().to_string()));
                        source.set(Source::Folder);
                    }
                });
            },
            Icon { width: 14, height: 14, icon: LdFolderOpen }
            "{i18n::t(&lang, \"btnPanoMapSelect\")}"
        }
    }
}

/// The button that cuts a saved picture into its six square faces. The outcome is written into `note`.
#[component]
pub fn CubeButton(lang: String, path: PathBuf, quality: u8, note: Signal<String>) -> Element {
    let mut busy = use_signal(|| false);
    let text = i18n::t(&lang, "tipPanoCube");
    rsx! {
        button {
            class: "uis-btn ico subtle",
            title: "{text}",
            "aria-label": "{text}",
            disabled: busy(),
            onclick: move |_| {
                let (path, lang) = (path.clone(), lang.clone());
                busy.set(true);
                note.set(String::new());
                spawn(async move {
                    let result = tokio::task::spawn_blocking(move || engine::cube::write_faces(&path, quality)).await;
                    note.set(match result {
                        Ok(Ok(_)) => i18n::t(&lang, "msgPanoCubeDone"),
                        Ok(Err(e)) => crate::view::error_text(&lang, &e),
                        Err(_) => i18n::t(&lang, "errPanoEncode"),
                    });
                    busy.set(false);
                });
            },
            Icon { width: 14, height: 14, icon: LdBox }
        }
    }
}

/// The Map tab. `batch` is every picture the downloads of this session saved.
#[component]
pub fn LibraryView(lang: String, options: Signal<Options>, places: Signal<Places>, state: LibraryState, pano: Pano, batch: Vec<PathBuf>) -> Element {
    let t = |key: &str| i18n::t(&lang, key);
    let mut source = state.source;
    let mut ready = use_signal(|| false);
    let mut selected = use_signal(|| None::<usize>);
    let mut problem = use_signal(String::new);
    let cube_note = use_signal(String::new);

    // The pictures, read off the UI thread; again whenever the source, the folder or the batch changes.
    let scanned = use_resource(use_reactive!(|(batch,)| async move {
        let (which, dir) = (source(), state.folder(places));
        tokio::task::spawn_blocking(move || match which {
            Source::Batch => engine::library::read_all(&batch),
            Source::Folder => engine::library::scan(std::path::Path::new(&dir), &AtomicBool::new(false)),
        })
        .await
        .unwrap_or_default()
    }));
    let items: Vec<Item> = scanned.read().clone().unwrap_or_default();
    let scanning = scanned.read().is_none();

    // The map: its script starts once; it says when it can take points.
    use_future(move || async move {
        ensure_library().await;
        let mut channel = document::eval(LIBRARY_MAP);
        while let Ok(message) = channel.recv::<Value>().await {
            if let Some(why) = message.get("error").and_then(Value::as_str) {
                problem.set(why.to_owned());
            } else if message.get("ready").is_some() {
                ready.set(true);
            } else if let Some(i) = message.get("select").and_then(Value::as_i64) {
                selected.set(usize::try_from(i).ok());
            }
        }
    });

    // New pictures: the points go to the map, which fits them in view; nothing is picked.
    let points = items.iter().map(|i| [i.lat, i.lng]).collect::<Vec<_>>();
    use_effect(use_reactive!(|(points,)| {
        if !ready() {
            return;
        }
        selected.set(None);
        let json = serde_json::to_string(&points).unwrap_or_else(|_| "[]".into());
        spawn(async move {
            let _ = document::eval(&format!("if (window.__pnLib) window.__pnLib.set({json});")).await;
        });
    }));
    // A pick from the list buttons moves the map to it.
    use_effect(move || {
        let i = selected().map_or(-1, |i| i as i64);
        spawn(async move {
            let _ = document::eval(&format!("if (window.__pnLib) window.__pnLib.select({i});")).await;
        });
    });

    let count = items.len();
    let counted = t("msgPanoMapCount").replace("{n}", &count.to_string());
    let current = selected().and_then(|i| items.get(i).cloned());
    // The medium picture of the one picked.
    let picked = current.clone();
    let preview = use_resource(use_reactive!(|(picked,)| async move {
        let path = picked?.path;
        let of = path.clone();
        let bytes = tokio::task::spawn_blocking(move || engine::job::preview_file(&path)).await.ok().and_then(Result::ok);
        // With the file it was made from: the previous picture's stays here while the next one is made.
        Some((of, bytes.map(|b| jpeg_address(&b))))
    }));

    let export = {
        let items = items.clone();
        move |_| {
            let (json, window) = (engine::library::geojson(&items), dioxus::desktop::window());
            spawn(async move {
                let dialog = rfd::AsyncFileDialog::new().set_parent(&window.window).set_file_name("panoramas.geojson").add_filter("GeoJSON", &["geojson", "json"]);
                if let Some(file) = dialog.save_file().await {
                    let _ = std::fs::write(file.path(), json);
                }
            });
        }
    };

    rsx! {
        div { class: "pn-lib",
            div { class: "pn-lib-bar",
                button {
                    class: if source() == Source::Batch { "uis-chp on" } else { "uis-chp" },
                    onclick: move |_| source.set(Source::Batch),
                    "{t(\"btnPanoMapNew\")}"
                }
                button {
                    class: if source() == Source::Folder { "uis-chp on" } else { "uis-chp" },
                    onclick: move |_| source.set(Source::Folder),
                    "{t(\"btnPanoMapAll\")}"
                }
                span { class: "pn-lib-count",
                    if !scanning {
                        "{counted}"
                    }
                }
            }
            div { class: "pn-lib-body",
                div { class: "pn-lib-left",
                    div { id: "pn-lib-map", class: "pn-map" }
                    div { class: "pn-lib-tools",
                        button { class: "uis-btn", onclick: move |_| { let _ = document::eval("if (window.__pnLib) window.__pnLib.center();"); }, "{t(\"btnPanoMapCenter\")}" }
                        button { class: "uis-btn", disabled: items.is_empty(), onclick: export, "{t(\"btnPanoMapExport\")}" }
                    }
                    if !problem().is_empty() {
                        div { class: "pn-problem", "{t(\"errPanoMap\")} ({problem})" }
                    }
                }
                div { class: "pn-lib-right",
                    if let Some(item) = current {
                        {
                            let at = selected().unwrap_or(0);
                            let (file, view_file, cube_file) = (item.path.clone(), item.path.clone(), item.path.clone());
                            let place = format!("{:.6}, {:.6}", item.lat, item.lng);
                            let map_url = format!("https://www.google.com/maps/search/?api=1&query={:.6},{:.6}", item.lat, item.lng);
                            let view_url = item.pano_id.as_ref().map(|id| format!("https://www.google.com/maps/@?api=1&map_action=pano&pano={id}"));
                            let size = if item.width > 0 { format!("{}×{}", item.width, item.height) } else { String::new() };
                            let heading = item.heading.map(|h| format!("{}°", h.round() as i64)).unwrap_or_default();
                            rsx! {
                                div { class: "pn-lib-nav",
                                    button { class: "uis-btn ico subtle", title: "{t(\"btnNewsClose\")}", onclick: move |_| selected.set(None), Icon { width: 14, height: 14, icon: LdX } }
                                    span { class: "pn-lib-pos", "{at + 1} / {count}" }
                                    button { class: "uis-btn ico subtle", title: "{t(\"tipPanoMapPrev\")}", disabled: at == 0, onclick: move |_| selected.set(Some(at.saturating_sub(1))), Icon { width: 14, height: 14, icon: LdChevronLeft } }
                                    button { class: "uis-btn ico subtle", title: "{t(\"tipPanoMapNext\")}", disabled: at + 1 >= count, onclick: move |_| selected.set(Some(at + 1)), Icon { width: 14, height: 14, icon: LdChevronRight } }
                                }
                                match preview.read().clone().flatten().filter(|(of, _)| *of == item.path) {
                                    Some((_, Some(src))) => rsx! { img { class: "pn-lib-preview", src: "{src}" } },
                                    Some((_, None)) => rsx! { div { class: "pn-lib-preview pn-problem", "{t(\"errPanoViewer\")}" } },
                                    None => rsx! { div { class: "pn-lib-preview", "{t(\"msgPanoViewerLoading\")}" } },
                                }
                                div { class: "pn-lib-actions",
                                    button { class: "uis-btn ico subtle", title: "{t(\"tipPanoViewer\")}", onclick: move |_| pano.open(ViewSource::File(view_file.clone())), Icon { width: 14, height: 14, icon: LdGlobe } }
                                    CubeButton { lang: lang.clone(), path: cube_file, quality: options.peek().quality, note: cube_note }
                                    button { class: "uis-btn ico subtle", title: "{t(\"tipPanoShowFile\")}", onclick: move |_| show_in_folder(&file), Icon { width: 14, height: 14, icon: LdFolderOpen } }
                                    button { class: "uis-btn ico subtle", title: "{t(\"tipPanoOpenMap\")}", onclick: move |_| { let _ = open::that(&map_url); }, Icon { width: 14, height: 14, icon: LdMapPin } }
                                    if let Some(url) = view_url {
                                        button { class: "uis-btn ico subtle", title: "{t(\"tipPanoOpenView\")}", onclick: move |_| { let _ = open::that(&url); }, Icon { width: 14, height: 14, icon: LdExternalLink } }
                                    }
                                }
                                if !cube_note().is_empty() {
                                    div { class: "pn-lib-note", "{cube_note}" }
                                }
                                dl { class: "pn-lib-info",
                                    dt { "{t(\"lblPanoMapFile\")}" }
                                    dd { title: "{item.path.display()}", "{item.path.display()}" }
                                    dt { "{t(\"lblPanoMapId\")}" }
                                    dd { "{item.pano_id.clone().unwrap_or_default()}" }
                                    dt { "{t(\"lblPanoMapPlace\")}" }
                                    dd { "{place}" }
                                    dt { "{t(\"lblPanoMapDate\")}" }
                                    dd { "{item.date.clone().unwrap_or_default()}" }
                                    dt { "{t(\"lblPanoMapSize\")}" }
                                    dd { "{size}" }
                                    dt { "{t(\"lblPanoMapHeading\")}" }
                                    dd { "{heading}" }
                                }
                            }
                        }
                    } else if !scanning && items.is_empty() {
                        p { class: "pn-note", "{t(\"msgPanoMapEmpty\")}" }
                    } else {
                        p { class: "pn-note", "{t(\"msgPanoMapPick\")}" }
                    }
                }
            }
        }
    }
}
