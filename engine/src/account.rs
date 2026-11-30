//! The picture of the signed-in Google account, for the sign-in button.
//!
//! Google has no public address for "who is this session": the account list its own browser asks for is used. The
//! answer is `["gaia.l.a.r", [account, …]]`, an account being a list read by position (3 = e-mail, 9 = 0 when the
//! session is no longer good, 14 = 1 when signed out). The picture's place in that list is not relied on: it is the
//! entry that is an address of Google's picture host. Nothing else of the answer is read or kept. An unofficial
//! address: whatever it answers, no picture is an ordinary outcome and never an error to show.

use crate::net::Net;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::Value;

/// The host account pictures are served from (and its sub-domains).
const PICTURE_HOST: &str = "googleusercontent.com";

/// The signed-in account's picture as a `data:` address, or `None` when there is none to be had. `cookie` is the
/// `Cookie` header the accounts address would get in a browser; the picture itself is fetched without it.
pub fn picture(net: &Net, cookie: &str) -> Option<String> {
    let answer = net.ask_accounts(cookie)?;
    let (status, body) = Net::default().get_once(&picture_address(&answer)?).ok()?;
    if status != 200 {
        return None;
    }
    let kind = kind_of(&body)?;
    Some(format!("data:{kind};base64,{}", STANDARD.encode(body)))
}

/// The picture's address of the first account that is still signed in (the one a search is asked as).
fn picture_address(answer: &str) -> Option<String> {
    let value: Value = serde_json::from_str(answer).ok()?;
    if value.get(0)?.as_str()? != "gaia.l.a.r" {
        return None;
    }
    let account = value.get(1)?.as_array()?.iter().find_map(|a| {
        let a = a.as_array()?;
        let flag = |i: usize| a.get(i).and_then(Value::as_i64);
        (a.get(3)?.is_string() && flag(9) != Some(0) && flag(14) != Some(1)).then_some(a)
    })?;
    account.iter().filter_map(Value::as_str).find(|s| is_picture_address(s)).map(str::to_owned)
}

/// An `https` address on the picture host, and nothing that only looks like one.
fn is_picture_address(address: &str) -> bool {
    let Some(rest) = address.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !host.contains('@') && host.strip_suffix(PICTURE_HOST).is_some_and(|sub| sub.is_empty() || sub.ends_with('.'))
}

/// The kind of picture these bytes are, by their first ones; `None` for anything else.
fn kind_of(bytes: &[u8]) -> Option<&'static str> {
    use image::ImageFormat;
    match image::guess_format(bytes).ok()? {
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One account as the answer writes it, with made-up values.
    fn account(picture: &str, valid: u8, signed_out: u8) -> String {
        format!(r#"["gaia.l.a",1,"A Name","someone@example.com","{picture}",1,1,0,null,{valid},"100",null,null,null,{signed_out}]"#)
    }

    fn answer(accounts: &[String]) -> String {
        format!(r#"["gaia.l.a.r",[{}]]"#, accounts.join(","))
    }

    #[test]
    fn the_picture_of_the_first_signed_in_account_is_read() {
        let one = "https://lh3.googleusercontent.com/a/one=s48-c";
        let two = "https://lh3.googleusercontent.com/a/two=s48-c";
        assert_eq!(picture_address(&answer(&[account(one, 1, 0), account(two, 1, 0)])).as_deref(), Some(one));
        assert_eq!(picture_address(&answer(&[account(one, 0, 0), account(two, 1, 0)])).as_deref(), Some(two), "a dead session");
        assert_eq!(picture_address(&answer(&[account(one, 1, 1), account(two, 1, 0)])).as_deref(), Some(two), "signed out");
    }

    #[test]
    fn an_answer_with_no_picture_gives_none() {
        // What is answered without a session (asked for real, 2026-11-29).
        assert_eq!(picture_address(r#"["gaia.l.a.r",[]]"#), None);
        assert_eq!(picture_address(&answer(&[account("", 1, 0)])), None);
        assert_eq!(picture_address("<!DOCTYPE html><html></html>"), None);
        assert_eq!(picture_address(r#"["something else",[]]"#), None);
    }

    #[test]
    fn only_the_picture_host_is_asked() {
        assert!(is_picture_address("https://lh3.googleusercontent.com/a/x"));
        for other in [
            "http://lh3.googleusercontent.com/a/x",
            "https://evilgoogleusercontent.com/a/x",
            "https://googleusercontent.com.example.org/a/x",
            "https://lh3.googleusercontent.com@example.org/a/x",
            "https://example.org/?u=.googleusercontent.com",
        ] {
            assert!(!is_picture_address(other), "{other}");
        }
    }

    #[test]
    fn only_a_picture_is_shown() {
        assert_eq!(kind_of(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 0]), Some("image/jpeg"));
        assert_eq!(kind_of(b"\x89PNG\r\n\x1a\n0000"), Some("image/png"));
        assert_eq!(kind_of(b"<html>not a picture</html>"), None);
    }

    /// Live: the address still answers its list, empty for a session that does not exist.
    #[test]
    #[ignore]
    fn live_a_made_up_session_has_no_picture() {
        let net = Net::new(std::time::Duration::from_secs(20));
        let answer = net.ask_accounts("SID=not-a-session").expect("the account list answers");
        assert!(answer.starts_with(r#"["gaia.l.a.r","#), "{answer}");
        assert_eq!(picture_address(&answer), None);
    }
}
