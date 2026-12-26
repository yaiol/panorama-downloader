//! Settings > General: export the settings and the list of panoramas to a file, and bring such a file back.
//!
//! `data` in the file holds `settings` and `links`. The Google sign-in stays out, as do logs and caches.

use crate::{
    catalog::{UisBackupError, UisStgBackup, file_name, pack, unpack},
    i18n, links,
    list::Entry,
    list_view::ListState,
    settings::{self, Places, SearchDensity, Settings},
};
use dioxus::prelude::*;
use serde_json::{Value, json};
use std::fs;

const APP: &str = env!("CARGO_PKG_NAME");
/// What was there before the last import, in the app's own folder. It is an export like any other: it can be imported.
const KEPT: &str = "before-import.json";

#[derive(Clone)]
struct Incoming {
    settings: Settings,
    /// `None` = the file holds no list: the one there is stays.
    links: Option<Vec<Entry>>,
}

/// What the field says after an export or an import.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Said {
    Imported,
    OtherApp,
    BadFile,
    Failed,
}

/// The text of an export of what is there now.
fn export_text(current: &Settings, rows: &[Entry]) -> Option<String> {
    let data = json!({ "settings": serde_json::to_value(current).ok()?, "links": links::to_value(rows)? });
    Some(pack(APP, env!("CARGO_PKG_VERSION"), data))
}

/// What an export brings, or why it is refused.
fn incoming(text: &str) -> Result<Incoming, Said> {
    let data = unpack(APP, text).map_err(|e| match e {
        UisBackupError::OtherApp => Said::OtherApp,
        UisBackupError::NotABackup => Said::BadFile,
    })?;
    let settings = data.get("settings").and_then(|s| settings::parse(&s.to_string())).ok_or(Said::BadFile)?;
    let links = match data.get("links") {
        None | Some(Value::Null) => None,
        Some(rows) => Some(links::from_value(rows).ok_or(Said::BadFile)?),
    };
    Ok(Incoming { settings, links })
}

#[component]
pub fn BackupSetting(
    mut lang: Signal<String>,
    mut theme: Signal<String>,
    mut options: Signal<engine::job::Options>,
    mut places: Signal<Places>,
    search: SearchDensity,
    on_search: EventHandler<SearchDensity>,
    list: ListState,
) -> Element {
    let mut pending = use_signal(|| Option::<Incoming>::None);
    // The words are looked up at each render: an import may change the language.
    let mut said = use_signal(|| Option::<Said>::None);
    let current = move || Settings { lang: lang.peek().clone(), theme: theme.peek().clone(), options: options.peek().clone(), places: places.peek().clone(), search };
    // A running download holds rows of the list: an import waits for it.
    let busy = list.busy();
    let code = lang();
    let t = |key: &str| i18n::t(&code, key);
    let (message, failed) = match said() {
        None => (String::new(), false),
        Some(now) => (
            match now {
                Said::Imported => t("msgStgBackupImported"),
                Said::OtherApp => t("msgStgBackupOtherApp"),
                Said::BadFile => t("msgStgBackupBadFile"),
                Said::Failed => t("msgStgBackupFailed"),
            },
            now != Said::Imported,
        ),
    };

    rsx! {
        UisStgBackup {
            label: t("lblStgBackup"),
            hint: t("msgStgBackupHint"),
            btn_export: t("btnStgBackupExport"),
            btn_import: t("btnStgBackupImport"),
            message,
            failed,
            disabled: busy,
            asking: pending.read().is_some() && !busy,
            ask_title: t("ttlStgBackupAsk"),
            ask_text: t("msgStgBackupAsk"),
            btn_cancel: t("btnStgBackupCancel"),
            btn_replace: t("btnStgBackupReplace"),
            on_export: move |_| {
                let window = dioxus::desktop::window();
                spawn(async move {
                    said.set(None);
                    let picked = rfd::AsyncFileDialog::new().set_parent(&window.window).set_file_name(file_name(crate::APP_NAME).await).add_filter("JSON", &["json"]).save_file().await;
                    let Some(file) = picked else { return };
                    let written = export_text(&current(), &list.entries()).is_some_and(|text| fs::write(file.path(), text).is_ok());
                    if !written {
                        said.set(Some(Said::Failed));
                    }
                });
            },
            on_import: move |_| {
                let window = dioxus::desktop::window();
                spawn(async move {
                    said.set(None);
                    let Some(file) = rfd::AsyncFileDialog::new().set_parent(&window.window).add_filter("JSON", &["json"]).pick_file().await else { return };
                    match fs::read_to_string(file.path()).map_err(|_| Said::BadFile).and_then(|text| incoming(&text)) {
                        Ok(new) => pending.set(Some(new)),
                        Err(why) => said.set(Some(why)),
                    }
                });
            },
            on_replace: move |_| {
                let Some(new) = pending.write().take() else { return };
                // No copy of what is there, no import.
                let kept = settings::folder().zip(export_text(&current(), &list.entries())).is_some_and(|(dir, text)| fs::create_dir_all(&dir).is_ok() && fs::write(dir.join(KEPT), text).is_ok());
                if !kept {
                    said.set(Some(Said::Failed));
                    return;
                }
                lang.set(new.settings.lang);
                theme.set(new.settings.theme);
                options.set(new.settings.options);
                places.set(new.settings.places);
                on_search.call(new.settings.search);
                if let Some(rows) = new.links {
                    list.replace(rows);
                }
                said.set(Some(Said::Imported));
            },
            on_cancel: move |_| pending.set(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_brings_back_the_settings_and_the_list() {
        let current = Settings { theme: "dark".to_owned(), ..Settings::default() };
        let rows = links::from_value(&json!([{ "line": "abc" }, { "line": "" }])).unwrap();
        let back = incoming(&export_text(&current, &rows).unwrap()).ok().unwrap();
        assert!(back.settings == current);
        assert_eq!(back.links.unwrap(), rows);
        for data in [json!({}), json!({ "settings": [] }), json!({ "settings": {}, "links": 4 })] {
            assert!(incoming(&pack(APP, "1.0.0", data)).is_err());
        }
    }
}
