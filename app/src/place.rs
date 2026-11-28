//! The header's place search: what is typed goes to Photon (a free search over OpenStreetMap, no key) a pause after the
//! last key, and a pick moves the search's map there.

use crate::catalog::{UisPopAlign, UisPopover};
use crate::i18n;
use dioxus::prelude::*;
use dioxus_free_icons::{Icon, icons::ld_icons::LdSearch};
use serde_json::Value;
use std::time::Duration;

#[derive(Clone, PartialEq, Debug)]
struct Place {
    name: String,
    /// Street, town, region and country, as far as the service knows them.
    around: String,
    /// Longitude, latitude.
    at: [f64; 2],
    /// West, north, east, south: for a place that has a size.
    extent: Option<[f64; 4]>,
}

#[derive(Clone, PartialEq)]
enum Answer {
    Places(Vec<Place>),
    Nothing,
    Failed,
}

/// The places of one answer of the service (GeoJSON). `typed` names a place that has no name of its own.
fn places(answer: &Value, typed: &str) -> Vec<Place> {
    answer["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|feature| {
            let at = &feature["geometry"]["coordinates"];
            let at = [at[0].as_f64()?, at[1].as_f64()?];
            let properties = &feature["properties"];
            let text = |key: &str| properties[key].as_str().filter(|s| !s.is_empty());
            let name = text("name").or_else(|| text("city")).or_else(|| text("street")).unwrap_or(typed).to_owned();
            let town = text("city").filter(|town| Some(*town) != text("name"));
            let around = [text("street"), town, text("state"), text("country")].into_iter().flatten().collect::<Vec<_>>().join(", ");
            let extent = serde_json::from_value::<[f64; 4]>(properties["extent"].clone()).ok();
            Some(Place { name, around, at, extent })
        })
        .collect()
}

/// Ask the service. The page asks, as a browser does.
async fn ask(typed: &str) -> Answer {
    let query = serde_json::to_string(typed).unwrap_or_default();
    let script = format!("try {{ const r = await fetch('https://photon.komoot.io/api/?limit=6&q=' + encodeURIComponent({query})); return await r.json(); }} catch (e) {{ return null; }}");
    match document::eval(&script).join::<Value>().await {
        Ok(answer) if answer["features"].is_array() => {
            let list = places(&answer, typed);
            if list.is_empty() { Answer::Nothing } else { Answer::Places(list) }
        }
        _ => Answer::Failed,
    }
}

/// Move the search's map to the place: the whole of it when the service gives its box, else its point.
fn go(place: &Place) {
    let script = match place.extent {
        Some([west, north, east, south]) => format!("if (window.__pnMap) window.__pnMap.fitBounds([[{west}, {south}], [{east}, {north}]], {{ padding: 40, maxZoom: 17 }});"),
        None => {
            let [lng, lat] = place.at;
            format!("if (window.__pnMap) window.__pnMap.flyTo({{ center: [{lng}, {lat}], zoom: 15 }});")
        }
    };
    let _ = document::eval(&script);
}

/// The field's name on the page: its list is placed against it.
const FIELD: &str = "pn-place";

/// The field and, under it, what was found.
#[component]
pub fn PlaceSearch(lang: String) -> Element {
    let mut typed = use_signal(String::new);
    let mut answer = use_signal(|| None::<Answer>);
    let mut open = use_signal(|| false);
    // The number of the last change of the field: an answer to an earlier one is dropped.
    let mut change = use_signal(|| 0_u64);

    let mut input = move |value: String| {
        let mine = *change.peek() + 1;
        change.set(mine);
        let query = value.trim().to_owned();
        typed.set(value);
        if query.chars().count() < 3 {
            open.set(false);
            answer.set(None);
            return;
        }
        spawn(async move {
            tokio::time::sleep(Duration::from_millis(400)).await;
            if *change.peek() != mine {
                return;
            }
            let got = ask(&query).await;
            if *change.peek() != mine {
                return;
            }
            answer.set(Some(got));
            open.set(true);
        });
    };

    let t = |key: &str| i18n::t(&lang, key);
    let hint = t("lblPanoMapSearch");
    rsx! {
        // ⚠ One box around the field AND its list: the list's node is moved to the end of the page, and with the list at
        // this component's own root, the next view change put the field down there beside it.
        div { class: "uis-barh-search pn-place-header",
            div { id: FIELD, class: "uis-txt-search",
                span { class: "uis-txt-search-glyph", Icon { width: 14, height: 14, icon: LdSearch } }
                input {
                    class: "uis-txt-search-input",
                    r#type: "search",
                    autocomplete: "off",
                    placeholder: "{hint}",
                    "aria-label": "{hint}",
                    value: "{typed}",
                    oninput: move |e| input(e.value()),
                    // Enter takes the first place found.
                    onkeydown: move |e| {
                        if e.key() == Key::Enter {
                            if let Some(Answer::Places(list)) = answer.peek().clone() {
                                if let Some(first) = list.first() {
                                    go(first);
                                    open.set(false);
                                }
                            }
                        }
                    },
                }
            }
            UisPopover { anchor_id: FIELD, open: open(), on_close: move |_| open.set(false), align: UisPopAlign::Left, min_width_anchor: true,
                match answer() {
                    Some(Answer::Places(list)) => rsx! {
                        for (n, place) in list.into_iter().enumerate() {
                            button {
                                key: "{n}",
                                r#type: "button",
                                class: "uis-pop-item",
                                onclick: {
                                    let place = place.clone();
                                    move |_| {
                                        go(&place);
                                        open.set(false);
                                    }
                                },
                                div { class: "pn-place",
                                    b { "{place.name}" }
                                    span { class: "pn-place-around", "{place.around}" }
                                }
                            }
                        }
                    },
                    Some(Answer::Nothing) => rsx! { button { r#type: "button", class: "uis-pop-item", disabled: true, "{t(\"msgPanoMapNone\")}" } },
                    Some(Answer::Failed) => rsx! { button { r#type: "button", class: "uis-pop-item", disabled: true, "{t(\"msgPanoMapSearchFailed\")}" } },
                    None => rsx! {},
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_answer_is_read_with_what_each_place_has() {
        let answer = json!({ "features": [
            { "geometry": { "coordinates": [0.99, 47.12] }, "properties": { "name": "Loches", "city": "Loches", "state": "Centre", "country": "France", "extent": [0.9, 47.2, 1.1, 47.0] } },
            { "geometry": { "coordinates": [1.0, 47.0] }, "properties": { "street": "Rue Basse", "city": "Ligueil" } },
            { "properties": { "name": "nowhere" } },
        ] });
        let found = places(&answer, "loches");
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].name.as_str(), found[0].around.as_str()), ("Loches", "Centre, France"));
        assert_eq!(found[0].extent, Some([0.9, 47.2, 1.1, 47.0]));
        assert_eq!((found[1].name.as_str(), found[1].around.as_str()), ("Ligueil", "Rue Basse, Ligueil"));
        assert_eq!(found[1].extent, None);
    }
}
