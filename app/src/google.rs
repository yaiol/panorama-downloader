//! Signing in to a Google account, so the area search is asked as a signed-in person would ask it.
//!
//! The sign-in happens on Google's own page, in a small window of its own (a second run of this program, because the
//! main window sends every web address it is given to the system's browser). The window and the main window keep
//! their cookies in the same folder, so what the sign-in window collects is there for the main window to read. The
//! password is typed on Google's page and never reaches this app; only the cookies do, and they go back to Google
//! with the area search and nowhere else.

use std::path::PathBuf;

/// The argument that makes this program show the sign-in window instead of the app.
pub const SIGN_IN_ARG: &str = "--google-sign-in";

/// The address a search is asked at: the cookies sent are the ones this address would get in a browser.
const SEARCH_ADDRESS: &str = "https://www.google.com/maps/rpc/photo/listentityphotos";

const SIGN_IN_URL: &str = "https://accounts.google.com/signin/v2/identifier?continue=https%3A%2F%2Fwww.google.com%2Fmaps";

/// Whether this platform can show the sign-in window (the other one has no window it can be put in).
pub const AVAILABLE: bool = cfg!(any(windows, target_os = "macos"));

/// Where both windows keep their web data (cookies included).
pub fn data_dir() -> Option<PathBuf> {
    Some(crate::settings::folder()?.join("webview"))
}

/// The cookies this program holds for Google, from the main window.
fn cookies() -> Vec<(String, String)> {
    dioxus::desktop::window()
        .webview
        .cookies_for_url(SEARCH_ADDRESS)
        .map(|all| all.iter().map(|c| (c.name().to_owned(), c.value().to_owned())).collect())
        .unwrap_or_default()
}

/// Is a Google account signed in? (Its session cookies are there.)
pub fn signed_in() -> bool {
    cookies().iter().any(|(name, _)| matches!(name.as_str(), "SID" | "SAPISID" | "__Secure-1PSID"))
}

/// The `Cookie` header for the area search, or `None` when there is nothing to send.
pub fn cookie_header() -> Option<String> {
    let all = cookies();
    if all.is_empty() {
        return None;
    }
    Some(all.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join("; "))
}

/// Forget the account: every Google cookie goes.
pub fn sign_out() {
    let webview = &dioxus::desktop::window().webview;
    if let Ok(all) = webview.cookies() {
        for c in all.iter().filter(|c| c.domain().is_some_and(|d| d.contains("google"))) {
            let _ = webview.delete_cookie(c);
        }
    }
}

/// Start the sign-in window as a program of its own. `title` is the window's title, in the user's language.
pub fn open_window(title: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg(SIGN_IN_ARG).arg(title).spawn();
    }
}

/// The sign-in window: Google's page, nothing else, until it is closed.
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
    let Ok(_webview) = WebViewBuilder::new_with_web_context(&mut context).with_url(SIGN_IN_URL).build(&window) else {
        return;
    };
    event_loop.run(move |event, _, flow| {
        let _keep = (&window, &_webview);
        *flow = ControlFlow::Wait;
        if let Event::WindowEvent { event: WindowEvent::CloseRequested, .. } = event {
            *flow = ControlFlow::Exit;
        }
    });
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn run_sign_in_window(_title: &str) {}
