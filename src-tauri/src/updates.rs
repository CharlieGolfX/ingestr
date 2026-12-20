//! Automatic updates (cargo feature "updater"). Without the feature the commands report that
//! updates are not set up, so the UI can hide them; see RELEASING.md for turning it on.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct UpdateInfo {
    /// false: this build has no updater (no signing key configured)
    pub enabled: bool,
    pub current: String,
    /// newer version available, if any
    pub version: Option<String>,
    pub notes: Option<String>,
}

#[cfg(feature = "updater")]
mod imp {
    use super::UpdateInfo;
    use tauri::{AppHandle, Emitter};
    use tauri_plugin_updater::UpdaterExt;

    pub async fn check(app: AppHandle) -> Result<UpdateInfo, String> {
        let current = app.package_info().version.to_string();
        let up = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
        Ok(UpdateInfo { enabled: true, current, version: up.as_ref().map(|u| u.version.clone()), notes: up.and_then(|u| u.body) })
    }

    /// Download, verify the signature, install, then restart. Refused while ingests run.
    pub async fn install(app: AppHandle) -> Result<(), String> {
        if crate::ingest::running_jobs() > 0 {
            return Err("Wait for the running ingests to finish before updating.".into());
        }
        let Some(up) = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())? else {
            return Err("Ingestr is up to date.".into());
        };
        let (mut got, a) = (0u64, app.clone());
        let data = up
            .download(
            move |chunk, total| {
                got += chunk as u64;
                let _ = a.emit("update-progress", (got, total));
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
        // An ingest may have started (a card was inserted) while this was downloading.
        if crate::ingest::running_jobs() > 0 {
            return Err("An ingest started, so the update was not installed. Try again when it is finished.".into());
        }
        up.install(data).map_err(|e| e.to_string())?;
        app.restart();
    }
}

#[cfg(not(feature = "updater"))]
mod imp {
    use super::UpdateInfo;
    use tauri::AppHandle;

    pub async fn check(app: AppHandle) -> Result<UpdateInfo, String> {
        Ok(UpdateInfo { enabled: false, current: app.package_info().version.to_string(), version: None, notes: None })
    }

    pub async fn install(_app: AppHandle) -> Result<(), String> {
        Err("This build of Ingestr can't update itself.".into())
    }
}

#[tauri::command]
pub async fn check_update(app: tauri::AppHandle) -> Result<UpdateInfo, String> {
    imp::check(app).await
}

#[tauri::command]
pub async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    imp::install(app).await
}
