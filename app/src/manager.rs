//! Settings > Destinations: the list on the left (drag a row to reorder, new, duplicate, delete), the folder, the file
//! name and the sub-folder per city of the selected one on the right. Every change is stored at once, there is no Save
//! button. The saved order is the order of the panel's drop-down too.
//!
//! ⚠ NO HARDCODED UI STRINGS. The names between percent signs are what the pattern is written with, and stay literal;
//! everything else goes through the t() lookup with a literal key at the call site.

use crate::catalog::{UisLvwEditor, UisLvwRow, uis_lvw_move};
use crate::i18n;
use crate::settings::{self, Places};
use dioxus::prelude::*;
use dioxus_free_icons::{Icon, icons::ld_icons::LdFolderOpen};
use engine::destination::{self, Destination};

/// The key of the Settings tab of the destinations.
pub const DESTINATIONS: &str = "destinations";

fn edit_destination(mut places: Signal<Places>, id: &str, edit: impl FnOnce(&mut Destination)) {
    if let Some(d) = places.write().destinations.iter_mut().find(|d| d.id == id) {
        edit(d);
    }
}

/// The id of a pattern's text box, so a click on a name can ask the box where its caret is.
fn pattern_box_id(id: &str) -> String {
    format!("dst-file-{id}")
}

/// A click on a name puts it in the pattern AT THE CARET (over the selection, when there is one), not at the end:
/// the box is asked where its caret is (a box keeps it while the button has the focus), the name is spliced in, and the
/// caret goes back after it, in the box.
fn add_token(places: Signal<Places>, id: String, token: &'static str) {
    spawn(async move {
        let box_id = pattern_box_id(&id);
        let mut ev = document::eval(&format!(
            "const b = document.getElementById('{box_id}'); dioxus.send(b ? [b.selectionStart, b.selectionEnd] : [-1, -1]);"
        ));
        let (from, to) = match ev.recv::<[i64; 2]>().await {
            Ok([a, b]) if a >= 0 && b >= 0 => (a as usize, b as usize),
            _ => (usize::MAX, usize::MAX),
        };
        let current = places.peek().destinations.iter().find(|d| d.id == id).map(|d| d.pattern.clone());
        let Some(text) = current else { return };
        let (next, caret) = with_token(&text, from, to, token);
        edit_destination(places, &id, |d| d.pattern = next);
        // After the page has taken the new text: back into the box, the caret after the name just placed.
        let _ = document::eval(&format!(
            "setTimeout(() => {{ const b = document.getElementById('{box_id}'); if (b) {{ b.focus(); b.setSelectionRange({caret}, {caret}); }} }}, 30);"
        ));
    });
}

/// `text` with `%token%` put over the span from..to (positions in UTF-16 units, as a box reports them; either one past
/// the end, or `usize::MAX`, = the end), and the caret position (UTF-16 units) just after the name.
fn with_token(text: &str, from: usize, to: usize, token: &str) -> (String, usize) {
    let byte = |pos: usize| {
        let mut units = 0usize;
        for (i, ch) in text.char_indices() {
            if units >= pos {
                return i;
            }
            units += ch.len_utf16();
        }
        text.len()
    };
    let (a, b) = (byte(from.min(to)), byte(from.max(to)));
    let name = format!("%{token}%");
    let caret = text[..a].encode_utf16().count() + name.encode_utf16().count();
    (format!("{}{}{}", &text[..a], name, &text[b..]), caret)
}

#[component]
pub fn DestinationEditor(lang: String, places: Signal<Places>) -> Element {
    let mut selected = use_signal(|| places.peek().destination_id.clone());

    let t = |key: &str| i18n::t(&lang, key);

    let dests = places.read().destinations.clone();
    let current = dests.iter().find(|d| d.id == selected()).unwrap_or(&dests[0]).clone();
    let cur_id = current.id.clone();
    let can_delete = dests.len() > 1;

    let s_new = t("btnMngNew");
    let s_dup = t("btnMngDuplicate");
    let s_del = t("btnMngDelete");
    let s_reorder = t("msgMngReorderHint");
    let s_name = t("lblDstName");
    let s_folder = t("lblPanoFolder");
    let s_browse = t("btnPanoBrowse");
    let s_pattern = t("lblPanoName");
    let s_hint = t("tipPanoName");
    let s_city = t("lblDstCityFolder");
    let s_city_hint = t("msgDstCityFolderHint");
    let s_preview = t("lblDstPreview");

    // Shown for a destination that names no folder: the app's own, which is where it writes.
    let own_folder = settings::folder_of(&Destination::default()).display().to_string();
    let example = destination::example(&current.pattern, current.city_folder)
        .split('/')
        .fold(settings::folder_of(&current), |path, part| path.join(part))
        .display()
        .to_string();

    let id_for_name = cur_id.clone();
    let id_for_folder = cur_id.clone();
    let id_for_browse = cur_id.clone();
    let id_for_pattern = cur_id.clone();
    let id_for_city = cur_id.clone();
    let id_for_dup = cur_id.clone();
    let id_for_del = cur_id.clone();

    rsx! {
        UisLvwEditor {
            items: dests
                .iter()
                .map(|d| {
                    let shown = if d.folder.trim().is_empty() { own_folder.clone() } else { d.folder.clone() };
                    UisLvwRow { key: d.id.clone(), name: d.name.clone(), sub: Some(shown), badge: None, fixed: false }
                })
                .collect::<Vec<_>>(),
            selected: cur_id.clone(),
            new_label: s_new.clone(),
            duplicate_label: s_dup,
            delete_label: s_del,
            hint: s_reorder,
            can_delete,
            on_select: move |id: String| {
                selected.set(id.clone());
                places.write().destination_id = id;
            },
            on_move: move |(from, over): (String, String)| uis_lvw_move(&mut places.write().destinations, |d| d.id.as_str(), &from, &over),
            on_new: move |_| {
                let d = Destination::new(&s_new, "");
                selected.set(d.id.clone());
                places.write().destinations.push(d);
            },
            on_duplicate: move |_| {
                let src = places.peek().destinations.iter().find(|d| d.id == id_for_dup).cloned();
                if let Some(mut d) = src {
                    d.id = destination::new_id();
                    d.name = format!("{} 2", d.name);
                    selected.set(d.id.clone());
                    places.write().destinations.push(d);
                }
            },
            on_delete: move |_| {
                let first = places.write().delete(&id_for_del);
                selected.set(first);
            },
            div { class: "uis-lvw-edit-form",
                div { class: "uis-fld-labelled",
                    label { class: "uis-fld-labelled-label", "{s_name}" }
                    input {
                        class: "uis-txt",
                        value: "{current.name}",
                        oninput: move |e| {
                            let v = e.value();
                            edit_destination(places, &id_for_name, |d| d.name = v);
                        },
                    }
                }
                div { class: "uis-fld-labelled",
                    label { class: "uis-fld-labelled-label", "{s_folder}" }
                    div { class: "uis-lvw-edit-row",
                        input {
                            class: "uis-txt",
                            value: "{current.folder}",
                            placeholder: "{own_folder}",
                            oninput: move |e| {
                                let v = e.value();
                                edit_destination(places, &id_for_folder, |d| d.folder = v);
                            },
                        }
                        button {
                            class: "uis-btn",
                            onclick: move |_| {
                                let id = id_for_browse.clone();
                                let window = dioxus::desktop::window();
                                let start = places.peek().destinations.iter().find(|d| d.id == id).map(settings::folder_of);
                                spawn(async move {
                                    let mut dialog = rfd::AsyncFileDialog::new().set_parent(&window.window);
                                    if let Some(dir) = start.filter(|dir| dir.is_dir()) {
                                        dialog = dialog.set_directory(dir);
                                    }
                                    if let Some(dir) = dialog.pick_folder().await {
                                        let v = dir.path().display().to_string();
                                        edit_destination(places, &id, |d| d.folder = v);
                                    }
                                });
                            },
                            Icon { width: 14, height: 14, icon: LdFolderOpen }
                            "{s_browse}"
                        }
                    }
                }
                div { class: "uis-fld-labelled",
                    label { class: "uis-fld-labelled-label", "{s_pattern}" }
                    input {
                        id: "{pattern_box_id(&cur_id)}",
                        class: "uis-txt",
                        value: "{current.pattern}",
                        oninput: move |e| {
                            let v = e.value();
                            edit_destination(places, &id_for_pattern, |d| d.pattern = v);
                        },
                    }
                    div { class: "uis-lvw-edit-tokens",
                        for token in engine::tokens::NAMES {
                            {
                                let id = cur_id.clone();
                                rsx! {
                                    button {
                                        key: "{token}",
                                        class: "uis-chp",
                                        onclick: move |_| add_token(places, id.clone(), token),
                                        "%{token}%"
                                    }
                                }
                            }
                        }
                    }
                    p { class: "uis-hnt", "{s_hint}" }
                }
                div { class: "uis-fld-labelled",
                    label { class: "uis-chk-lbl",
                        input {
                            r#type: "checkbox",
                            class: "uis-chk-box",
                            checked: current.city_folder,
                            onchange: move |e| {
                                let on = e.checked();
                                edit_destination(places, &id_for_city, |d| d.city_folder = on);
                            },
                        }
                        "{s_city}"
                    }
                    p { class: "uis-hnt", "{s_city_hint}" }
                }
                div { class: "uis-fld-labelled",
                    label { class: "uis-fld-labelled-label", "{s_preview}" }
                    div { class: "uis-lvw-edit-example", "{example}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::with_token;

    #[test]
    fn a_name_goes_in_at_the_caret_over_a_selection() {
        assert_eq!(with_token("%p%", 0, 0, "year"), ("%year%%p%".to_owned(), 6));
        assert_eq!(with_token("%p%-x", 4, 5, "i"), ("%p%-%i%".to_owned(), 7));
        assert_eq!(with_token("%p%", usize::MAX, usize::MAX, "lat"), ("%p%%lat%".to_owned(), 8));
    }

    #[test]
    fn positions_are_utf16_units_as_the_box_reports_them() {
        // "é" is one unit, "𝄞" (outside the BMP) is two: a caret after both is at 3.
        assert_eq!(with_token("é𝄞x", 3, 3, "i"), ("é𝄞%i%x".to_owned(), 6));
    }
}
