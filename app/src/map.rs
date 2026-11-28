//! The map the area is drawn on. The map library and the drawing script are embedded and run in the window through
//! `document::eval`; the corners come back as a list after every change, and a failure comes back as `{ "error": … }`.

use crate::i18n;
use dioxus::prelude::*;
use engine::area::Point;
use serde_json::{Value, json};

const MAP_LIBRARY: &str = include_str!("../assets/map/maplibre-gl.js");
const MAP_STYLE: &str = include_str!("../assets/map/maplibre-gl.css");
const MAP_CREDITS: &str = include_str!("../assets/map/map-credits.js");
const DRAWING: &str = include_str!("../assets/map/area-map.js");

/// The map library, run in the page once (it is too big to send as a message) with its stylesheet and the folding of the
/// maps' credit added. Every map needs it first.
pub async fn ensure_library() {
    let loaded: Result<String, _> = document::eval("return typeof window.maplibregl;").join::<String>().await;
    if loaded.as_deref().is_ok_and(|v| v == "undefined") {
        let style = serde_json::to_string(MAP_STYLE).unwrap_or_default();
        let _ = document::eval(&format!("const s = document.createElement('style'); s.textContent = {style}; document.head.appendChild(s);")).await;
        let _ = document::eval(MAP_LIBRARY).await;
        let _ = document::eval(MAP_CREDITS).await;
    }
}

/// Where the route of a path that follows the streets stands.
#[derive(Clone, PartialEq, Debug)]
pub enum Streets {
    Finding,
    /// The route, as the points of one line.
    Line(Vec<Point>),
    Failed,
}

/// The points of a message, `[[lat, lng], …]`.
fn points(list: &Value) -> Option<Vec<Point>> {
    serde_json::from_value::<Vec<[f64; 2]>>(list.clone()).ok().map(|l| l.into_iter().map(|[lat, lng]| Point { lat, lng }).collect())
}

/// What a message says of the route: `None` when the shape does not follow the streets.
fn streets_of(value: &Value) -> Option<Streets> {
    match value.as_str() {
        Some("finding") => Some(Streets::Finding),
        Some(_) => Some(Streets::Failed),
        None => points(value).map(Streets::Line),
    }
}

/// The map, with the drawing tools over it. `corners`, `path` and `streets` are read once, when the map opens, and written after
/// every change.
#[component]
pub fn AreaMap(lang: String, corners: Signal<Vec<Point>>, path: Signal<bool>, streets: Signal<Option<Streets>>, width: Signal<f64>) -> Element {
    let mut problem = use_signal(String::new);
    let shown_lang = lang.clone();
    use_future(move || {
        let lang = lang.clone();
        async move {
            let labels = json!({
                "move": i18n::t(&lang, "tipPanoToolMove"),
                "polygon": i18n::t(&lang, "tipPanoToolPolygon"),
                "path": i18n::t(&lang, "tipPanoToolPath"),
                "rect": i18n::t(&lang, "tipPanoToolRect"),
                "street": i18n::t(&lang, "tipPanoToolStreet"),
                "undo": i18n::t(&lang, "tipPanoAreaUndo"),
                "clear": i18n::t(&lang, "tipPanoAreaClear"),
                "fixMap": i18n::t(&lang, "lblPanoMapFix"),
            });
            let start: Vec<[f64; 2]> = corners.peek().iter().map(|p| [p.lat, p.lng]).collect();
            ensure_library().await;
            // What the script starts from is written in front of it: a message to a script that has not started is lost.
            let init = json!({ "labels": labels, "corners": start, "path": *path.peek(), "street": streets.peek().is_some(), "width": *width.peek() });
            let mut channel = document::eval(&format!("const init = {init};\n{DRAWING}"));
            while let Ok(message) = channel.recv::<Value>().await {
                if let Some(why) = message.get("error").and_then(Value::as_str) {
                    problem.set(why.to_owned());
                } else if let Some(list) = message.get("corners").and_then(points) {
                    path.set(message.get("path").and_then(Value::as_bool).unwrap_or(false));
                    streets.set(message.get("streets").and_then(streets_of));
                    corners.set(list);
                }
            }
        }
    });

    // The strip's width is typed outside the map: the map redraws it.
    use_effect(move || {
        let w = width();
        spawn(async move {
            let _ = document::eval(&format!("if (window.__pnWidth) window.__pnWidth({w});")).await;
        });
    });

    rsx! {
        div { id: "pn-map", class: "pn-map" }
        if !problem().is_empty() {
            div { class: "pn-problem", "{i18n::t(&shown_lang, \"errPanoMap\")} ({problem})" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_map_says_of_a_route_is_read() {
        assert_eq!(streets_of(&json!(null)), None);
        assert_eq!(streets_of(&json!("finding")), Some(Streets::Finding));
        assert_eq!(streets_of(&json!("failed")), Some(Streets::Failed));
        assert_eq!(streets_of(&json!([[48.0, 2.0], [48.1, 2.0]])), Some(Streets::Line(vec![Point { lat: 48.0, lng: 2.0 }, Point { lat: 48.1, lng: 2.0 }])));
    }
}
