use std::path::Path;
use windows::core::{Interface, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastActivatedEventArgs, ToastNotification, ToastNotificationManager};
use winreg::enums::{HKEY_CURRENT_USER, KEY_ALL_ACCESS};
use winreg::RegKey;

pub const AUMID: &str = "Mountwise.Mountwise";
const KEY: &str = r"Software\Classes\AppUserModelId\Mountwise.Mountwise";
const ICON: &[u8] = include_bytes!("../assets/logo-128.png");

pub fn register(data_dir: &Path) -> Result<(), String> {
    let icon = data_dir.join("notification-icon.png");
    if std::fs::read(&icon).ok().as_deref() != Some(ICON) {
        std::fs::write(&icon, ICON).map_err(|e| e.to_string())?;
    }
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(KEY).map_err(|e| e.to_string())?;
    key.set_value("DisplayName", &"Mountwise").map_err(|e| e.to_string())?;
    key.set_value("IconUri", &icon.to_string_lossy().into_owned()).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn unregister() {
    if let Ok(parent) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Classes\AppUserModelId", KEY_ALL_ACCESS)
    {
        let _ = parent.delete_subkey_all(AUMID);
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

pub fn xml(text: &str, launch: &str, buttons: &[(&str, &str)]) -> String {
    let actions: String = buttons
        .iter()
        .map(|(label, id)| {
            format!(r#"<action content="{}" arguments="{}" activationType="foreground"/>"#, escape(label), escape(id))
        })
        .collect();
    format!(
        r#"<toast launch="{}" activationType="foreground"><visual><binding template="ToastGeneric"><text>Mountwise</text><text>{}</text></binding></visual>{}<audio silent="true"/></toast>"#,
        escape(launch),
        escape(text),
        if actions.is_empty() { String::new() } else { format!("<actions>{}</actions>", actions) }
    )
}

pub fn show(
    text: &str,
    launch: &str,
    buttons: &[(&str, &str)],
    on_action: impl Fn(String) + Send + 'static,
) -> Result<ToastNotification, String> {
    let run = || -> windows::core::Result<ToastNotification> {
        let doc = XmlDocument::new()?;
        doc.LoadXml(&HSTRING::from(xml(text, launch, buttons)))?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;
        toast.SetGroup(&HSTRING::from("mountwise"))?;
        toast.Activated(&TypedEventHandler::<ToastNotification, windows::core::IInspectable>::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                if let Ok(a) = args.cast::<ToastActivatedEventArgs>() {
                    on_action(a.Arguments()?.to_string());
                }
            }
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID))?.Show(&toast)?;
        Ok(toast)
    };
    run().map_err(|e| e.message())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_xml_escapes_text_and_lists_buttons() {
        let x = xml("A <b> & \"c\"", "open", &[("Retry now", "retry")]);
        assert!(x.contains("<text>A &lt;b&gt; &amp; &quot;c&quot;</text>"));
        assert!(x.contains(r#"<action content="Retry now" arguments="retry" activationType="foreground"/>"#));
        assert!(!xml("x", "open", &[]).contains("<actions>"));
    }
}
