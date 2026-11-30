//! What is under the header: the view on screen (the search, the list with the download settings beside it, or the map).

use crate::area_view::{AreaState, AreaView};
use crate::catalog::{UisFldLabelled, UisNum};
use crate::i18n;
use crate::library_view::{LibraryState, LibraryView};
use crate::list_view::{ListState, ListView};
use crate::settings::{self, Places};
use crate::viewer::Pano;
use base64::Engine;
use dioxus::prelude::*;
use dioxus_free_icons::{
    Icon,
    icons::ld_icons::{LdFolder, LdGlobe, LdList, LdMap, LdSearch},
};
use engine::error::{ErrKind, PanoError};
use engine::job::{Format, Options};

/// The drop-down entry that picks a folder for this run: no destination has this id.
const PICK_ID: &str = "pick";

/// The sentence for a failed panorama, in the user's language, with the raw reason after it when there is one.
pub(crate) fn error_text(lang: &str, e: &PanoError) -> String {
    let t = |key: &str| i18n::t(lang, key);
    let sentence = match e.kind {
        ErrKind::NotAnId => t("errPanoNotAnId"),
        ErrKind::ShortLink => t("errPanoShortLink"),
        ErrKind::Unsupported => t("errPanoUnsupported"),
        ErrKind::TooManyRequests => t("errPanoTooMany"),
        ErrKind::BadStatus => t("errPanoBadStatus"),
        ErrKind::Parse => t("errPanoParse"),
        ErrKind::NoImage => t("errPanoNoImage"),
        ErrKind::Network => t("errPanoNetwork"),
        ErrKind::Tiles => t("errPanoTiles"),
        ErrKind::Encode => t("errPanoEncode"),
        ErrKind::City => t("errPanoCity"),
        ErrKind::Save => t("errPanoSave"),
        ErrKind::Exists => t("errPanoExists"),
        ErrKind::PatternNotUnique => t("errPanoPattern"),
        ErrKind::Aborted => String::new(),
    };
    if e.detail.is_empty() { sentence } else { format!("{sentence} ({})", e.detail) }
}

/// A JPEG held in memory, as an address the page can show.
pub(crate) fn jpeg_address(jpeg: &[u8]) -> String {
    format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg))
}

/// Open the file manager with the file selected (its folder where the platform cannot select).
pub(crate) fn show_in_folder(file: &std::path::Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let arg = format!("/select,\"{}\"", file.display());
        if std::process::Command::new("explorer").raw_arg(arg).spawn().is_ok() {
            return;
        }
    }
    if let Some(dir) = file.parent() {
        let _ = open::that(dir);
    }
}

/// What the window shows: the search on a map (the first), the list of panoramas to download (links and IDs) and the
/// map of the pictures already saved. The 360° view (`viewer::Pano`) is drawn over whichever it is.
#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Search,
    List,
    Map,
}

/// The header's four buttons, welded into one group: which of them is on says what the window shows.
#[component]
pub fn ViewButtons(lang: String, mut tab: Signal<Tab>, pano: Pano) -> Element {
    let on = |of: Tab| !pano.on() && tab() == of;
    let class = |active: bool| if active { "uis-btn ico active" } else { "uis-btn ico" };
    // Choosing a view leaves the 360° one, the view already chosen too.
    let mut choose = move |of: Tab| {
        tab.set(of);
        pano.leave();
    };
    let (search, list, map) = (i18n::t(&lang, "lblPanoTabSearch"), i18n::t(&lang, "lblPanoTabList"), i18n::t(&lang, "lblPanoTabMap"));
    let look = i18n::t(&lang, "tipPanoViewer");
    rsx! {
        div { class: "uis-barh-grp",
            button {
                class: class(on(Tab::Search)),
                title: "{search}",
                "aria-label": "{search}",
                "aria-pressed": "{on(Tab::Search)}",
                onclick: move |_| choose(Tab::Search),
                Icon { width: 14, height: 14, icon: LdSearch }
            }
            button {
                class: class(on(Tab::List)),
                title: "{list}",
                "aria-label": "{list}",
                "aria-pressed": "{on(Tab::List)}",
                onclick: move |_| choose(Tab::List),
                Icon { width: 14, height: 14, icon: LdList }
            }
            button {
                class: class(on(Tab::Map)),
                title: "{map}",
                "aria-label": "{map}",
                "aria-pressed": "{on(Tab::Map)}",
                onclick: move |_| choose(Tab::Map),
                Icon { width: 14, height: 14, icon: LdMap }
            }
            button {
                class: class(pano.on()),
                title: "{look}",
                "aria-label": "{look}",
                "aria-pressed": "{pano.on()}",
                onclick: move |_| pano.show(),
                Icon { width: 14, height: 14, icon: LdGlobe }
            }
        }
    }
}

#[component]
pub fn View(lang: String, options: Signal<Options>, mut places: Signal<Places>, mut tab: Signal<Tab>, library: LibraryState, pano: Pano, list: ListState, area: AreaState, on_manage: EventHandler<()>) -> Element {
    let t = |key: &str| i18n::t(&lang, key);
    let mut pick_nonce = use_signal(|| 0u32);
    let p = places();
    let destination_id = p.current().id;
    let folder_tip = t("tipMainFolder");
    let edit_destinations = t("tipMainEditDestinations");
    let o = options();
    // The settings do not change under a running download.
    let busy = list.busy();
    let zoom_label = |n: u32| t("lblPanoZoomLevel").replace("{n}", &n.to_string()).replace("{px}", &(512u32 << n).to_string());
    let zoom_now = o.zoom.min(5);
    let format_value = o.format.ext();

    rsx! {
        div { class: if tab() != Tab::List { "pn-layout-full" } else { "pn-layout" },
            div { class: "pn-main",
                if tab() == Tab::Search {
                    AreaView { lang: lang.clone(), state: area, list, pano, on_added: move |_| tab.set(Tab::List) }
                }
                if tab() == Tab::Map {
                    LibraryView { lang: lang.clone(), options, places, state: library, pano, batch: list.saved() }
                }
                if tab() == Tab::List {
                    ListView { lang: lang.clone(), list, options, places, pano }
                }
            }
            // The download settings belong to the download, which is on the list: the other views show none of them.
            if tab() == Tab::List {
            div { class: "uis-pnl pn-options",
                h3 { class: "pn-options-title", "{t(\"ttlPanoOptions\")}" }
                UisFldLabelled { compact: true, label: t("lblPanoFolder"), title: folder_tip.clone(),
                    select {
                        class: "uis-ddn-std",
                        title: "{folder_tip}",
                        "aria-label": "{folder_tip}",
                        // A new key rebuilds the box after the folder picker closes: cancelled, it must not go on
                        // showing the pick entry as if it were the choice.
                        key: "{pick_nonce}",
                        value: "{destination_id}",
                        disabled: busy,
                        onchange: move |e| {
                            let chosen = e.value();
                            if chosen == PICK_ID {
                                // Owned by the app's window: opened from the drop-down's own pop-up, a dialog without an owner came up behind it.
                                let window = dioxus::desktop::window();
                                let start = settings::folder_of(&places.peek().current());
                                spawn(async move {
                                    let mut dialog = rfd::AsyncFileDialog::new().set_parent(&window.window);
                                    if start.is_dir() {
                                        dialog = dialog.set_directory(start);
                                    }
                                    if let Some(dir) = dialog.pick_folder().await {
                                        places.write().pick_folder_once(dir.path());
                                    }
                                    pick_nonce += 1;
                                });
                            } else {
                                places.write().destination_id = chosen;
                            }
                        },
                        for d in p.destinations.iter().chain(p.picked.iter()) {
                            option { key: "{d.id}", value: "{d.id}", selected: d.id == destination_id, "{d.name}" }
                        }
                        option { value: PICK_ID, "{t(\"lblMainDestPick\")}" }
                    }
                    button {
                        class: "uis-btn ico",
                        title: "{edit_destinations}",
                        "aria-label": "{edit_destinations}",
                        onclick: move |_| on_manage.call(()),
                        Icon { width: 14, height: 14, icon: LdFolder }
                    }
                }
                UisFldLabelled { label: t("lblPanoSize"),
                    select {
                        class: "uis-ddn-std",
                        disabled: busy,
                        value: "{zoom_now}",
                        onchange: move |e| {
                            if let Ok(z) = e.value().parse::<u32>() {
                                options.write().zoom = z;
                            }
                        },
                        for n in (0..=5u32).rev() {
                            option { value: "{n}", selected: n == zoom_now, "{zoom_label(n)}" }
                        }
                    }
                }
                UisFldLabelled { label: t("lblPanoFormat"), compact: true,
                    select {
                        class: "uis-ddn-std",
                        disabled: busy,
                        value: "{format_value}",
                        onchange: move |e| {
                            options.write().format = match e.value().as_str() {
                                "png" => Format::Png,
                                "webp" => Format::Webp,
                                _ => Format::Jpg,
                            };
                        },
                        option { value: "jpg", selected: o.format == Format::Jpg, "JPEG" }
                        option { value: "png", selected: o.format == Format::Png, "PNG" }
                        option { value: "webp", selected: o.format == Format::Webp, "WebP" }
                    }
                }
                if o.format == Format::Jpg {
                    UisFldLabelled { label: t("lblPanoQuality"), compact: true,
                        UisNum {
                            value: Some(f64::from(o.quality)),
                            min: Some(1.0),
                            max: Some(100.0),
                            width: "64px",
                            disabled: busy,
                            on_change: move |v: Option<f64>| {
                                if let Some(v) = v {
                                    options.write().quality = v.round().clamp(1.0, 100.0) as u8;
                                }
                            },
                        }
                    }
                }
                UisFldLabelled { label: t("lblPanoMaxWidth"), compact: true,
                    UisNum {
                        value: Some(f64::from(o.scale_width)),
                        min: Some(0.0),
                        max: Some(65536.0),
                        step: 256.0,
                        width: "84px",
                        disabled: busy,
                        on_change: move |v: Option<f64>| {
                            if let Some(v) = v {
                                options.write().scale_width = v.round().clamp(0.0, 65536.0) as u32;
                            }
                        },
                    }
                }
                if o.format == Format::Jpg {
                    label { class: "uis-chk-lbl",
                        input {
                            r#type: "checkbox",
                            class: "uis-chk-box",
                            disabled: busy,
                            checked: o.tags.location,
                            onchange: move |e| {
                                let mut w = options.write();
                                w.tags.location = e.checked();
                                w.tags.elevation = e.checked();
                                w.tags.direction = e.checked();
                            },
                        }
                        "{t(\"lblPanoTagPlace\")}"
                    }
                    label { class: "uis-chk-lbl",
                        input {
                            r#type: "checkbox",
                            class: "uis-chk-box",
                            disabled: busy,
                            checked: o.tags.pano_id,
                            onchange: move |e| {
                                let mut w = options.write();
                                w.tags.pano_id = e.checked();
                                w.tags.software = e.checked();
                            },
                        }
                        "{t(\"lblPanoTagId\")}"
                    }
                    label { class: "uis-chk-lbl",
                        input {
                            r#type: "checkbox",
                            class: "uis-chk-box",
                            disabled: busy,
                            checked: o.tags.copyright,
                            onchange: move |e| {
                                let mut w = options.write();
                                w.tags.copyright = e.checked();
                                w.tags.date = e.checked();
                            },
                        }
                        "{t(\"lblPanoTagCopy\")}"
                    }
                    label { class: "uis-chk-lbl",
                        input {
                            r#type: "checkbox",
                            class: "uis-chk-box",
                            disabled: busy,
                            checked: o.tags.xmp360,
                            onchange: move |e| options.write().tags.xmp360 = e.checked(),
                        }
                        "{t(\"lblPanoTagXmp\")}"
                    }
                }
                label { class: "uis-chk-lbl",
                    input {
                        r#type: "checkbox",
                        class: "uis-chk-box",
                        disabled: busy,
                        checked: o.sidecar,
                        onchange: move |e| options.write().sidecar = e.checked(),
                    }
                    "{t(\"lblPanoSidecar\")}"
                }
                label { class: "uis-chk-lbl",
                    input {
                        r#type: "checkbox",
                        class: "uis-chk-box",
                        disabled: busy,
                        checked: o.skip_errors,
                        onchange: move |e| options.write().skip_errors = e.checked(),
                    }
                    "{t(\"lblPanoSkip\")}"
                }
                UisFldLabelled { label: t("lblPanoWaitPano"), compact: true,
                    UisNum {
                        value: Some(f64::from(o.pano_delay.from)),
                        min: Some(0.0),
                        max: Some(600.0),
                        step: 0.5,
                        decimals: Some(1),
                        width: "64px",
                        disabled: busy,
                        on_change: move |v: Option<f64>| {
                            if let Some(v) = v {
                                let mut w = options.write();
                                w.pano_delay.from = v as f32;
                                w.pano_delay.to = w.pano_delay.to.max(v as f32);
                            }
                        },
                    }
                }
                UisFldLabelled { label: t("lblPanoWaitPanoTo"), compact: true,
                    UisNum {
                        value: Some(f64::from(o.pano_delay.to)),
                        min: Some(0.0),
                        max: Some(600.0),
                        step: 0.5,
                        decimals: Some(1),
                        width: "64px",
                        disabled: busy,
                        on_change: move |v: Option<f64>| {
                            if let Some(v) = v {
                                let mut w = options.write();
                                w.pano_delay.to = v as f32;
                                w.pano_delay.from = w.pano_delay.from.min(v as f32);
                            }
                        },
                    }
                }
                UisFldLabelled { label: t("lblPanoWaitTile"), compact: true,
                    UisNum {
                        value: Some(f64::from(o.tile_delay.from)),
                        min: Some(0.0),
                        max: Some(60.0),
                        step: 0.1,
                        decimals: Some(1),
                        width: "64px",
                        disabled: busy,
                        on_change: move |v: Option<f64>| {
                            if let Some(v) = v {
                                let mut w = options.write();
                                w.tile_delay.from = v as f32;
                                w.tile_delay.to = w.tile_delay.to.max(v as f32);
                            }
                        },
                    }
                }
                UisFldLabelled { label: t("lblPanoWaitTileTo"), compact: true,
                    UisNum {
                        value: Some(f64::from(o.tile_delay.to)),
                        min: Some(0.0),
                        max: Some(60.0),
                        step: 0.1,
                        decimals: Some(1),
                        width: "64px",
                        disabled: busy,
                        on_change: move |v: Option<f64>| {
                            if let Some(v) = v {
                                let mut w = options.write();
                                w.tile_delay.to = v as f32;
                                w.tile_delay.from = w.tile_delay.from.min(v as f32);
                            }
                        },
                    }
                }
                UisFldLabelled { label: t("lblPanoWorkers"), compact: true,
                    UisNum {
                        value: Some(o.workers as f64),
                        min: Some(1.0),
                        max: Some(8.0),
                        width: "64px",
                        disabled: busy,
                        on_change: move |v: Option<f64>| {
                            if let Some(v) = v {
                                options.write().workers = v.round().clamp(1.0, 8.0) as usize;
                            }
                        },
                    }
                }
            }
            }
        }
    }
}
