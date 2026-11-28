//! Panorama IDs: what kind an ID is, and how to find one in whatever the user pasted.
//!
//! Pure string work, no network. Everything here is tested against links of the shapes people copy.

use base64::{Engine, engine::general_purpose::STANDARD};

/// The kinds of ID a panorama can carry. `Classic` downloads by its tiles; `Reference` downloads as one picture, from the
/// address the search gave (`reference_line`); the others are recognised and refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// 22 characters: the normal ID of a street-level panorama.
    Classic,
    /// Starts `F:`: an old format nothing serves any more.
    Legacy,
    /// 64 characters, or starts `CAoS`: a photo sphere somebody uploaded.
    UserAdded,
    /// Starts `CI`: a picture somebody uploaded (a photo sphere), served as one image.
    Reference,
}

/// Why a pasted line gave no ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    /// A shortened link (`goo.gl/maps`, `maps.app.goo.gl`): its target is not in the text.
    ShortLink,
    /// A link, but no panorama ID in it.
    NoIdInLink,
    /// Not a link and not an ID.
    NotAnId,
}

/// The kind of `id`, or `None` when it is none of the known shapes.
pub fn kind(id: &str) -> Option<Kind> {
    if id.starts_with("F:") {
        Some(Kind::Legacy)
    } else if id.len() == 64 || id.starts_with("CAoS") {
        Some(Kind::UserAdded)
    } else if id.len() >= 20 && id.starts_with("CI") {
        Some(Kind::Reference)
    } else if id.len() == 22 && id.bytes().all(is_id_byte) {
        Some(Kind::Classic)
    } else {
        None
    }
}

fn is_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// The form an ID is kept in: a legacy ID written without its `F:`, and an `AF…` ID wrapped as a user-added one.
pub fn normalize(id: &str) -> String {
    if id.contains('/') && !id.starts_with("F:") && id.starts_with('-') {
        return format!("F:{id}");
    }
    if id.starts_with("AF") && (40..=56).contains(&id.len()) {
        let wrapped = STANDARD.encode(format!("CAoS{id}"));
        return format!("CAoSLE{}", &wrapped[6..]);
    }
    id.to_owned()
}

fn valid(candidate: &str) -> Option<String> {
    let c = candidate.trim().trim_matches(|ch| ch == '"' || ch == '\'' || ch == '`');
    if c.is_empty() {
        return None;
    }
    let n = normalize(c);
    kind(&n).map(|_| n)
}

/// The value of `name=` in a link's query or fragment, up to the next `&` or `#`.
fn query_value<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let needle = format!("{name}=");
    let mut from = 0;
    while let Some(at) = lower[from..].find(&needle) {
        let start = from + at;
        let preceded_ok = start == 0 || matches!(lower.as_bytes()[start - 1], b'?' | b'&' | b'#' | b'/');
        let value_start = start + needle.len();
        if preceded_ok {
            let rest = &text[value_start..];
            let end = rest.find(['&', '#']).unwrap_or(rest.len());
            return Some(&rest[..end]);
        }
        from = value_start;
    }
    None
}

/// Every token that follows `marker` ("!1s", "!2s") in a Maps data segment, up to the next `!`.
fn marked_tokens<'a>(text: &'a str, marker: &str) -> Vec<&'a str> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = text[from..].find(marker) {
        let start = from + at + marker.len();
        let rest = &text[start..];
        let end = rest.find(['!', '&', '#', '?']).unwrap_or(rest.len());
        found.push(&rest[..end]);
        from = start;
    }
    found
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%' && i + 2 < bytes.len() + 1).then(|| text.get(i + 1..i + 3)).flatten();
        if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The panorama ID in one pasted line: a bare ID, or a link that holds one.
pub fn from_input(line: &str) -> Result<String, InputError> {
    let line = line.trim();
    if let Some(id) = valid(line) {
        return Ok(id);
    }
    let decoded = percent_decode(line);
    let text = decoded.as_str();
    let lower = text.to_ascii_lowercase();
    let is_link = lower.contains("://") || lower.contains("www.") || lower.contains(".com/");
    if lower.contains("goo.gl/maps") || lower.contains(".app.goo.gl") {
        return Err(InputError::ShortLink);
    }
    for name in ["panoid", "pano", "image_key", "imagekey"] {
        if let Some(id) = query_value(text, name).and_then(valid) {
            return Ok(id);
        }
    }
    for marker in ["!1s", "!2s"] {
        for token in marked_tokens(text, marker) {
            if let Some(id) = valid(token) {
                return Ok(id);
            }
        }
    }
    if lower.contains("istreetview.com")
        && let Some(path) = text.split("://").last().and_then(|rest| rest.split_once('/')).map(|(_, p)| p)
        && let Some(id) = valid(path.split(['?', '#']).next().unwrap_or(""))
    {
        return Ok(id);
    }
    if let Some(rest) = lower.strip_prefix("panoid:")
        && let Some(id) = valid(&text[text.len() - rest.len()..])
    {
        return Ok(id);
    }
    Err(if is_link { InputError::NoIdInLink } else { InputError::NotAnId })
}

/// Where the pictures of reference IDs (photos people uploaded) are served.
pub const PICTURE_HOST: &str = "https://lh3.googleusercontent.com/";

/// The list line of a reference ID: the ID, a space, the picture's address without its size part. The ID alone is not
/// enough: that address comes with the search answer and nowhere else.
pub fn reference_line(id: &str, picture: &str) -> String {
    format!("{id} {picture}")
}

/// The ID and the picture address of a line made by `reference_line`, or `None` for any other line.
pub fn split_reference_line(line: &str) -> Option<(String, String)> {
    let mut parts = line.split_whitespace();
    let (id, picture) = (parts.next()?, parts.next()?);
    if parts.next().is_some() || kind(id) != Some(Kind::Reference) || !picture.starts_with(PICTURE_HOST) {
        return None;
    }
    Some((id.to_owned(), picture.to_owned()))
}

/// Everything in a pasted text that names a panorama, in the order written and without repeats: a reference line kept
/// whole, else each word that is an ID, a link holding one (given as the ID) or a short link (kept: it is opened later).
/// Any other word is left out, so a sentence around a link does no harm.
pub fn pasted(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    let mut add = |item: String| {
        if seen.insert(item.clone()) {
            found.push(item);
        }
    };
    for line in text.lines() {
        if let Some((id, picture)) = split_reference_line(line) {
            add(reference_line(&id, &picture));
            continue;
        }
        for word in line.split_whitespace() {
            // What often sticks to a link in a message or a list.
            let word = word.trim_matches(|c| matches!(c, '<' | '>' | '"' | '\'' | '`' | ',' | ';' | '(' | ')'));
            match from_input(word) {
                Ok(id) => add(id),
                Err(InputError::ShortLink) => add(word.to_owned()),
                Err(InputError::NoIdInLink | InputError::NotAnId) => {}
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "RcPiEWb07a5ra53LwnqMfA";

    #[test]
    fn a_bare_id_is_classic() {
        assert_eq!(from_input(ID), Ok(ID.to_owned()));
        assert_eq!(from_input(&format!("  \"{ID}\"  ")), Ok(ID.to_owned()));
        assert_eq!(kind(ID), Some(Kind::Classic));
    }

    #[test]
    fn the_shapes_of_the_other_kinds() {
        assert_eq!(kind("F:abc"), Some(Kind::Legacy));
        assert_eq!(kind("CAoSLEFGMVFpcE5xX1ZtUA"), Some(Kind::UserAdded));
        assert_eq!(kind("CIABIhDq1oFvYGhGtzp0fCJVM7rl"), Some(Kind::Reference));
        assert_eq!(kind("tooshort"), None);
        assert_eq!(kind(&"x".repeat(22)), Some(Kind::Classic));
        assert_eq!(kind("has space in it 22 chr"), None);
    }

    #[test]
    fn links_of_the_usual_shapes() {
        let links = [
            format!("https://www.google.com/maps/@?api=1&map_action=pano&pano={ID}"),
            format!("https://www.google.com/maps/@40.7165,-73.9834,3a,75y,90t/data=!3m6!1e1!3m4!1s{ID}!2e0!7i16384!8i8192"),
            format!("https://streetviewpixels-pa.googleapis.com/v1/tile?cb_client=maps_sv.tactile&panoid={ID}&zoom=1&x=0&y=0"),
            format!("https://www.google.com/maps/@40.7,-73.9,3a/data=!3m4!1e1!3m2!1s{ID}!2e0?entry=ttu&PANO={ID}"),
            format!("https://www.google.com/maps/@?api=1%26pano%3D{ID}"),
            format!("https://www.google.com/maps?imagekey=x&foo=!2s{ID}&z=1"),
            format!("panoid:{ID}"),
        ];
        for link in links {
            assert_eq!(from_input(&link), Ok(ID.to_owned()), "{link}");
        }
    }

    #[test]
    fn a_short_link_says_so() {
        assert_eq!(from_input("https://maps.app.goo.gl/AbCdEf"), Err(InputError::ShortLink));
        assert_eq!(from_input("https://goo.gl/maps/AbCdEf"), Err(InputError::ShortLink));
    }

    #[test]
    fn a_link_without_an_id_and_plain_text_differ() {
        assert_eq!(from_input("https://www.google.com/maps/@40.7,-73.9,15z"), Err(InputError::NoIdInLink));
        assert_eq!(from_input("hello"), Err(InputError::NotAnId));
        assert_eq!(from_input("https://example.com/?pano=short"), Err(InputError::NoIdInLink));
    }

    #[test]
    fn af_ids_are_wrapped() {
        let af = format!("AF1QipN{}", "a".repeat(40));
        let n = normalize(&af);
        assert!(n.starts_with("CAoSLE"));
        assert_eq!(kind(&n), Some(Kind::UserAdded));
        assert_eq!(normalize("-abc/def"), "F:-abc/def");
        assert_eq!(normalize(ID), ID);
    }

    #[test]
    fn a_pasted_text_gives_its_panoramas_once_each_and_nothing_else() {
        let other = "My-1UvpeAVsH8LPRYRmXng";
        let short = "https://maps.app.goo.gl/AbCdEf";
        let reference = reference_line("CIHM0ogKEICAgIDE8f-rCg", "https://lh3.googleusercontent.com/grass-cs/AAB");
        let text = format!(
            "look at this: <https://www.google.com/maps/@?api=1&map_action=pano&pano={ID}>,\r\n\n  {other}  {short}\n{reference}\n{ID}\nhttps://www.google.com/maps/@40.7,-73.9,15z"
        );
        assert_eq!(pasted(&text), vec![ID.to_owned(), other.to_owned(), short.to_owned(), reference]);
        assert!(pasted("nothing here\n").is_empty());
    }

    #[test]
    fn a_reference_line_holds_the_id_and_its_picture_address() {
        let (id, address) = ("CIHM0ogKEICAgIDE8f-rCg", "https://lh3.googleusercontent.com/grass-cs/AAB");
        let line = reference_line(id, address);
        assert_eq!(split_reference_line(&line), Some((id.to_owned(), address.to_owned())));
        assert_eq!(split_reference_line(&format!("  {id}   {address}  ")), Some((id.to_owned(), address.to_owned())));
        // Anything else is an ordinary line: a classic id, a lone reference id, another host, a third word.
        assert_eq!(split_reference_line("My-1UvpeAVsH8LPRYRmXng"), None);
        assert_eq!(split_reference_line(id), None);
        assert_eq!(split_reference_line(&format!("{id} https://example.com/x")), None);
        assert_eq!(split_reference_line(&format!("{line} more")), None);
        assert_eq!(split_reference_line(&format!("My-1UvpeAVsH8LPRYRmXng {address}")), None);
    }
}
