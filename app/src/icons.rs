//! The icons that are files (`FileIcon`).

use dioxus::prelude::*;

/// The Google mark of the header's account button: outlined while it offers to sign in, filled once signed in when
/// the account's picture cannot be had. From Streamline's logo set (the credit is in the README).
pub const GOOGLE_SIGN_IN: &str = include_str!("../assets/icon-streamline-logos-google-logo.svg");
pub const GOOGLE_SIGN_OUT: &str = include_str!("../assets/icon-streamline-logos-google-logo-solid.svg");

/// An icon that is a file: its shapes are put in the page as real elements, so it takes the
/// button's colour (`currentColor`) and the button's icon size, as a lucide glyph does.
#[component]
pub fn FileIcon(svg: &'static str, #[props(default = 14)] size: u32) -> Element {
    let (view_box, shapes) = file_icon_parts(svg);
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "{view_box}",
            xmlns: "http://www.w3.org/2000/svg",
            "aria-hidden": "true",
            dangerous_inner_html: "{shapes}",
        }
    }
}

/// The view box of an `.svg` file and what is between its `<svg ...>` and `</svg>`.
fn file_icon_parts(svg: &str) -> (&str, &str) {
    let open = svg.find("<svg").unwrap_or(0);
    let head_end = svg[open..].find('>').map_or(svg.len(), |i| open + i);
    let head = &svg[open..head_end];
    let view_box = head
        .find("viewBox=\"")
        .map(|i| &head[i + 9..])
        .and_then(|rest| rest.find('"').map(|end| &rest[..end]))
        .unwrap_or("0 0 24 24");
    let body_start = (head_end + 1).min(svg.len());
    let body_end = svg.rfind("</svg>").unwrap_or(svg.len()).max(body_start);
    (view_box, &svg[body_start..body_end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_icon_file_gives_its_view_box_and_shapes() {
        for svg in [GOOGLE_SIGN_IN, GOOGLE_SIGN_OUT] {
            let (view_box, shapes) = file_icon_parts(svg);
            assert_eq!(view_box, "0 0 24 24");
            assert!(shapes.starts_with("<path") && shapes.ends_with("/>"), "{shapes}");
        }
    }
}
