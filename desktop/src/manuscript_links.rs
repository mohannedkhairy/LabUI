//! Keep external documents out of the authenticated LabUI webview.
use tauri::Url;

fn web_address(raw: &str) -> Option<Url> {
    let rest = raw.strip_prefix("https://").or_else(|| raw.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.ends_with(':')
        || raw.chars().any(|c| c == '\\' || c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.has_host() && url.port() != Some(0)).then_some(url)
}

#[cfg(not(windows))]
fn launch(url: Url) -> bool {
    let program = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    std::process::Command::new(program)
        .arg(url.as_str())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(windows)]
fn launch(url: Url) -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let address: Vec<u16> = url.as_str().encode_utf16().chain(Some(0)).collect();
    // SAFETY: the NUL-terminated address lives through the call. The default
    // handler receives one parsed web URL and no command-line parameters.
    let result = unsafe {
        ShellExecuteW(null_mut(), null(), address.as_ptr(), null(), null(), SW_SHOWNORMAL)
    };
    result as isize > 32
}

#[tauri::command]
pub async fn open_manuscript_link(window: tauri::WebviewWindow, url: String) -> Result<(), ()> {
    if window.label() != "main" {
        return Err(());
    }
    let address = web_address(&url).ok_or(())?;
    let opened = tauri::async_runtime::spawn_blocking(move || launch(address)).await.map_err(|_| ())?;
    opened.then_some(()).ok_or(())
}

#[cfg(test)]
mod tests {
    use super::web_address;

    #[test]
    fn only_plain_web_links_reach_the_system_handler() {
        for bad in ["file:///tmp/link", "javascript:alert(1)", "data:text/plain,hello",
                    "https://user@host", "https://x:0", "https:///x", "https://x\\path",
                    "https://x\n", "https://bad host", "--help"] {
            assert!(web_address(bad).is_none(), "{bad}");
        }
        let url = "https://files.example/draft?a=1&b=2#page=4";
        assert_eq!(web_address(url).unwrap().as_str(), url);
    }
}
