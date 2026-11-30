//! Signing in to a Google account, so the area search is asked as a signed-in person would ask it.
//!
//! The sign-in happens on Google's own page, in a small window of its own (a second run of this program, because the
//! main window sends every web address it is given to the system's browser). The window and the main window keep
//! their cookies in the same folder, so what the sign-in window collects is there for the main window to read. The
//! password is typed on Google's page and never reaches this app; only the cookies do, and they go back to Google
//! and nowhere else: with the area search, and to ask for the account's picture (`engine::account`).

use dioxus::desktop::wry::WebView;
use engine::net::ACCOUNTS_ADDRESS;
use std::path::PathBuf;

/// The argument that makes this program show the sign-in window instead of the app.
pub const SIGN_IN_ARG: &str = "--google-sign-in";

/// The address a search is asked at: the cookies sent are the ones this address would get in a browser.
const SEARCH_ADDRESS: &str = "https://www.google.com/maps/rpc/photo/listentityphotos";

const SIGN_IN_URL: &str = "https://accounts.google.com/signin/v2/identifier?continue=https%3A%2F%2Fwww.google.com%2Fmaps";

/// Where Google sends the person once the sign-in is through (the `continue` address above).
#[cfg(any(windows, target_os = "macos"))]
const ARRIVAL_URL: &str = "https://www.google.com/maps";

/// How often the sign-in window looks whether it is done.
#[cfg(any(windows, target_os = "macos"))]
const ARRIVAL_CHECK: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether this platform can show the sign-in window (the other one has no window it can be put in).
pub const AVAILABLE: bool = cfg!(any(windows, target_os = "macos"));

/// Where both windows keep their web data (cookies included).
pub fn data_dir() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("webview"))
}

/// The cookies one of this program's windows holds for an address.
fn cookies_of(webview: &WebView, address: &str) -> Vec<(String, String)> {
    webview
        .cookies_for_url(address)
        .map(|all| all.iter().map(|c| (c.name().to_owned(), c.value().to_owned())).collect())
        .unwrap_or_default()
}

/// The cookies this program holds for an address of Google's, from the main window.
fn cookies(address: &str) -> Vec<(String, String)> {
    cookies_of(&dioxus::desktop::window().webview, address)
}

/// Cookies as one `Cookie` header, or `None` when there are none.
fn header_of(all: &[(String, String)]) -> Option<String> {
    (!all.is_empty()).then(|| all.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join("; "))
}

/// Do these cookies hold a Google account's session?
fn has_session(cookies: &[(String, String)]) -> bool {
    cookies.iter().any(|(name, _)| matches!(name.as_str(), "SID" | "SAPISID" | "__Secure-1PSID"))
}

/// Is a Google account signed in? (Its session cookies are there.)
pub fn signed_in() -> bool {
    has_session(&cookies(SEARCH_ADDRESS))
}

/// The `Cookie` header for the area search, or `None` when there is nothing to send.
pub fn cookie_header() -> Option<String> {
    header_of(&cookies(SEARCH_ADDRESS))
}

/// The `Cookie` header for asking which account is signed in, or `None` when there is nothing to send.
pub fn account_cookie_header() -> Option<String> {
    header_of(&cookies(ACCOUNTS_ADDRESS))
}

/// Forget the account: every Google cookie goes.
pub fn sign_out() {
    let webview = &dioxus::desktop::window().webview;
    if let Ok(all) = webview.cookies() {
        for c in all.iter().filter(|c| c.domain().is_some_and(|d| d.contains("google"))) {
            // A cookie of one host.
            let _ = webview.delete_cookie(c);
            // ⚠ A cookie of a whole domain (every session cookie) is only found by its name with the leading dot, which
            // `domain()` takes away, on the way out and again on the way back in: so it is given two.
            let mut whole = c.clone();
            whole.set_domain(format!("..{}", c.domain().unwrap_or_default()));
            let _ = webview.delete_cookie(&whole);
        }
    }
}

/// Start the sign-in window as a program of its own. `title` is the window's title, in the user's language.
pub fn open_window(title: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg(SIGN_IN_ARG).arg(title).spawn();
    }
}

/// The sign-in window: Google's page, nothing else. It closes by itself once the account is signed in, or when the
/// person closes it. "Signed in" is both the session and the arrival on the Maps page: whatever Google asks between
/// the password and that page (a second check, a reminder) stays on screen.
#[cfg(any(windows, target_os = "macos"))]
pub fn run_sign_in_window(title: &str) {
    use dioxus::desktop::tao::{
        dpi::LogicalSize,
        event::{Event, WindowEvent},
        event_loop::{ControlFlow, EventLoop},
        window::WindowBuilder,
    };
    use dioxus::desktop::wry::{WebContext, WebViewBuilder};
    let event_loop = EventLoop::new();
    let Ok(window) = WindowBuilder::new().with_title(title).with_inner_size(LogicalSize::new(520.0, 720.0)).build(&event_loop) else {
        return;
    };
    let mut context = WebContext::new(data_dir());
    let Ok(webview) = WebViewBuilder::new_with_web_context(&mut context).with_url(SIGN_IN_URL).build(&window) else {
        return;
    };
    // A thread keeps the time: a timed wait of the event loop itself was never woken in this window (seen on Windows).
    let tick = event_loop.create_proxy();
    std::thread::spawn(move || {
        while tick.send_event(()).is_ok() {
            std::thread::sleep(ARRIVAL_CHECK);
        }
    });
    event_loop.run(move |event, _, flow| {
        let _keep = &window;
        *flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *flow = ControlFlow::Exit,
            // The address first: the cookies are only asked for once Google has moved on.
            Event::UserEvent(()) if webview.url().is_ok_and(|u| u.starts_with(ARRIVAL_URL)) && has_session(&cookies_of(&webview, SEARCH_ADDRESS)) => {
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn run_sign_in_window(_title: &str) {}
