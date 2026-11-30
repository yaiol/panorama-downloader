//! File-name patterns: `%i%`, `%3i%`, `%p%`, `%lat%`... filled from one panorama.

/// What a pattern can name.
pub struct Fields<'a> {
    pub index: usize,
    pub pano_id: &'a str,
    pub lat: f64,
    pub lng: f64,
    pub elevation: Option<f64>,
    /// Degrees clockwise from north.
    pub heading: f64,
    pub zoom: u32,
    pub date: Option<(i32, u32, u32)>,
}

/// The default pattern: the ID alone is unique and says what the file is.
pub const DEFAULT_PATTERN: &str = "%p%";

/// True when a pattern gives a different name to each of several panoramas.
pub fn is_unique_per_pano(pattern: &str) -> bool {
    tokens(pattern).iter().any(|t| matches!(t.name.as_str(), "p" | "i"))
}

/// Every name a pattern knows, as written between the percent signs.
pub const NAMES: [&str; 10] = ["i", "p", "lat", "lng", "elev", "northdeg", "zoom", "year", "month", "day"];

struct Token {
    pad: usize,
    name: String,
}

fn parse_token(inner: &str) -> Option<Token> {
    let (pad, name) = match inner.chars().next() {
        Some(d) if d.is_ascii_digit() => (d.to_digit(10)? as usize, &inner[1..]),
        _ => (0, inner),
    };
    let padded_ok = matches!(name, "i" | "elev" | "northdeg" | "zoom");
    (NAMES.contains(&name) && (pad == 0 || padded_ok)).then(|| Token { pad, name: name.to_owned() })
}

fn tokens(pattern: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else { break };
        if let Some(t) = parse_token(&after[..end]) {
            out.push(t);
            rest = &after[end + 1..];
        } else {
            rest = after;
        }
    }
    out
}

/// A file name (no folder, no extension) from `pattern`, with characters a file name cannot hold replaced.
pub fn expand(pattern: &str, f: &Fields) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        match parse_token(&after[..end]) {
            Some(t) => {
                out.push_str(&value(&t, f));
                rest = &after[end + 1..];
            }
            None => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    sanitize(&out)
}

fn value(t: &Token, f: &Fields) -> String {
    let n = |v: i64| format!("{v:0>width$}", width = t.pad);
    match t.name.as_str() {
        "i" => n(f.index as i64),
        "p" => f.pano_id.to_owned(),
        "lat" => format!("{:.8}", f.lat),
        "lng" => format!("{:.8}", f.lng),
        "elev" => n(f.elevation.unwrap_or(0.0).round() as i64),
        "northdeg" => n(f.heading.round() as i64),
        "zoom" => n(f.zoom as i64),
        "year" => f.date.map_or("0000".to_owned(), |d| format!("{:04}", d.0)),
        "month" => f.date.map_or("00".to_owned(), |d| format!("{:02}", d.1)),
        "day" => f.date.map_or("00".to_owned(), |d| format!("{:02}", d.2)),
        _ => String::new(),
    }
}

fn sanitize(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
        .collect();
    let s = s.trim().trim_end_matches('.').to_owned();
    if s.is_empty() { "panorama".to_owned() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields() -> Fields<'static> {
        Fields { index: 7, pano_id: "RcPiEWb07a5ra53LwnqMfA", lat: 40.7165, lng: -73.98, elevation: Some(12.4), heading: 359.6, zoom: 5, date: Some((2019, 4, 0)) }
    }

    #[test]
    fn every_token_is_filled() {
        let name = expand("%p% %3i% %lat% %lng% %elev%m %northdeg% z%zoom% %year%-%month%-%day%", &fields());
        assert_eq!(name, "RcPiEWb07a5ra53LwnqMfA 007 40.71650000 -73.98000000 12m 360 z5 2019-04-00");
    }

    #[test]
    fn an_unknown_token_stays_as_typed() {
        assert_eq!(expand("100%_%p%", &fields()), "100%_RcPiEWb07a5ra53LwnqMfA");
        assert_eq!(expand("%nope% %p", &fields()), "%nope% %p");
    }

    #[test]
    fn a_name_a_file_system_cannot_hold_is_repaired() {
        assert_eq!(expand("a/b:c", &fields()), "a_b_c");
        assert_eq!(expand("...", &fields()), "panorama");
    }

    #[test]
    fn uniqueness_needs_the_id_or_the_index() {
        assert!(is_unique_per_pano("%p%"));
        assert!(is_unique_per_pano("view %3i%"));
        assert!(!is_unique_per_pano("view %zoom%"));
        assert!(!is_unique_per_pano("plain"));
    }
}
