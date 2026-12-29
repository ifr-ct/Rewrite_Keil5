#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use mcu_cli::ui::{AppUpdater, EmbeddedUiHandle, UpdateCheckResult};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use tauri::{AppHandle, Url, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_updater::UpdaterExt;

struct TauriAppUpdater {
    app: AppHandle,
    ui_handle: EmbeddedUiHandle,
}

impl AppUpdater for TauriAppUpdater {
    fn check(&self) -> Pin<Box<dyn Future<Output = Result<UpdateCheckResult, String>> + Send + '_>> {
        let app = self.app.clone();
        Box::pin(async move {
            let current_version = app.package_info().version.to_string();
            let updater = app.updater().map_err(|e| e.to_string())?;
            match updater.check().await.map_err(|e| e.to_string())? {
                Some(update) => Ok(UpdateCheckResult {
                    supported: true,
                    available: true,
                    current_version,
                    version: Some(update.version),
                    notes: update.body,
                }),
                None => Ok(UpdateCheckResult {
                    supported: true,
                    available: false,
                    current_version,
                    version: None,
                    notes: None,
                }),
            }
        })
    }

    fn install(&self) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + '_>> {
        let app = self.app.clone();
        let ui_handle = self.ui_handle.clone();
        Box::pin(async move {
            let updater = app.updater().map_err(|e| e.to_string())?;
            let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
                return Err("当前已是最新版本。".into());
            };
            update
                .download_and_install(|_, _| {}, || {})
                .await
                .map_err(|e| e.to_string())?;
            ui_handle.shutdown().await;
            app.restart();
        })
    }
}

fn main() {
    let (url, ui_handle) = tauri::async_runtime::block_on(mcu_cli::ui::start_embedded_ui_server(
        mcu_daemon::default_pipe_name(),
        0,
    ))
    .expect("failed to start embedded MCU Studio UI server");

    let parsed_url = Url::parse(&url).expect("invalid embedded UI server URL");

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let updater = Arc::new(TauriAppUpdater {
                app: app.handle().clone(),
                ui_handle: ui_handle.clone(),
            });
            tauri::async_runtime::block_on(ui_handle.set_updater(updater));

            let handle = ui_handle.clone();
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed_url.clone()))
                .title("Rust MCU Studio")
                .inner_size(1440.0, 900.0)
                .min_inner_size(1280.0, 720.0)
                .center()
                .build()?
                .on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { .. } = event {
                        let h = handle.clone();
                        tauri::async_runtime::block_on(h.shutdown());
                    }
                });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Rust MCU Studio desktop shell");
}
