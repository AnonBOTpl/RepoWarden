use crate::i18n::Message;
use tauri::{AppHandle, Url};
use tauri_plugin_opener::OpenerExt;

/// Opens external links from the webview, but only GitHub pages over HTTPS.
#[tauri::command]
pub fn open_external_link(app: AppHandle, url: String) -> Result<(), Message> {
    let parsed = Url::parse(&url).map_err(|_| Message::from("error.open_link"))?;
    if parsed.scheme() != "https"
        || parsed.host_str() != Some("github.com")
        || parsed.port().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return Err("error.open_link".into());
    }
    app.opener()
        .open_url(parsed.to_string(), None::<&str>)
        .map_err(|_| "error.open_link".into())
}
