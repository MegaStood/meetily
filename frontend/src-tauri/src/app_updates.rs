//! Whether this build looks for app updates.
//!
//! The updater's download addresses live in `plugins.updater.endpoints` in
//! `tauri.conf.json`. This fork leaves that list empty, because the official
//! Meetily address offers the official release, and installing it would
//! replace this version and its changes. The frontend reads the same setting
//! (`src/lib/app-updates.ts`); here it decides whether the tray offers
//! "Check for Updates".

use tauri::{AppHandle, Runtime};

/// True when the updater config names at least one update address.
pub fn endpoints_configured(updater: Option<&serde_json::Value>) -> bool {
    updater
        .and_then(|config| config.get("endpoints"))
        .and_then(|endpoints| endpoints.as_array())
        .is_some_and(|endpoints| !endpoints.is_empty())
}

/// True when the running app has somewhere to look for updates.
pub fn updates_enabled<R: Runtime>(app: &AppHandle<R>) -> bool {
    endpoints_configured(app.config().plugins.0.get("updater"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn needs_at_least_one_endpoint() {
        assert!(!endpoints_configured(None));
        assert!(!endpoints_configured(Some(&json!({ "pubkey": "k" }))));
        assert!(!endpoints_configured(Some(&json!({ "endpoints": [] }))));
        assert!(!endpoints_configured(Some(
            &json!({ "endpoints": "https://x" })
        )));
        assert!(endpoints_configured(Some(
            &json!({ "endpoints": ["https://x/latest.json"] })
        )));
    }

    /// Guards against a merge from upstream bringing the official address back.
    #[test]
    fn shipped_config_never_points_at_official_meetily_releases() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("tauri.conf.json parses");
        let updater = config.pointer("/plugins/updater");
        assert!(
            !endpoints_configured(updater),
            "updates must stay off until this fork has its own releases"
        );
        let text = config.to_string();
        assert!(!text.contains("Zackriya-Solutions/meeting-minutes/releases"));
        assert!(!text.contains("Zackriya-Solutions/meetily/releases"));
        assert_eq!(
            config.pointer("/bundle/createUpdaterArtifacts"),
            Some(&json!(false))
        );
    }
}
