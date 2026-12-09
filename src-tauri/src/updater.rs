use serde::Serialize;
use tauri::{AppHandle, Url};
use tauri_plugin_updater::{Updater, UpdaterExt};

const UPDATE_ENDPOINT: &str =
    "https://github.com/OM1GATTT/InferMeter/releases/latest/download/latest.json";

#[derive(Serialize)]
pub struct UpdateState {
    configured: bool,
    version: Option<String>,
}

#[tauri::command]
pub async fn check_update(app: AppHandle) -> Result<UpdateState, String> {
    let Some(updater) = updater(&app)? else {
        return Ok(UpdateState {
            configured: false,
            version: None,
        });
    };
    let update = updater.check().await.map_err(|error| error.to_string())?;
    Ok(UpdateState {
        configured: true,
        version: update.map(|update| update.version),
    })
}

#[tauri::command]
pub async fn install_update(app: AppHandle, version: String) -> Result<(), String> {
    let updater = updater(&app)?.ok_or("Automatic updates are unavailable in this build")?;
    let update = updater
        .check()
        .await
        .map_err(|error| error.to_string())?
        .filter(|update| update.version == version)
        .ok_or("The update changed. Check for updates again.")?;
    update
        .download_and_install(|_, _| {}, || {})
        .await
        .map_err(|error| error.to_string())
}

fn updater(app: &AppHandle) -> Result<Option<Updater>, String> {
    let Some(key) =
        option_env!("INFERMETER_UPDATER_PUBLIC_KEY").filter(|key| !key.trim().is_empty())
    else {
        return Ok(None);
    };
    let endpoint = Url::parse(UPDATE_ENDPOINT).expect("static update endpoint is a valid URL");
    app.updater_builder()
        .pubkey(key.trim())
        .endpoints(vec![endpoint])
        .and_then(|builder| builder.build())
        .map(Some)
        .map_err(|error| error.to_string())
}
