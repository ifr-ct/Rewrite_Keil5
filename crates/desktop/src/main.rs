#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::{Url, WebviewUrl, WebviewWindowBuilder};

fn main() {
    let (url, ui_handle) = tauri::async_runtime::block_on(mcu_cli::ui::start_embedded_ui_server(
        mcu_daemon::default_pipe_name(),
        0,
    ))
    .expect("failed to start embedded MCU Studio UI server");

    let parsed_url = Url::parse(&url).expect("invalid embedded UI server URL");
    let shutdown_done = Arc::new(AtomicBool::new(false));
    let shutdown_once = {
        let handle = ui_handle.clone();
        let done = Arc::clone(&shutdown_done);
        move || {
            if !done.swap(true, Ordering::SeqCst) {
                tauri::async_runtime::block_on(handle.shutdown());
            }
        }
    };
    let on_window_destroyed = shutdown_once.clone();

    let app = tauri::Builder::default()
        .setup(move |app| {
            let on_destroyed = on_window_destroyed.clone();
            WebviewWindowBuilder::new(app, "main", WebviewUrl::External(parsed_url.clone()))
                .title("Rust MCU Studio")
                .inner_size(1440.0, 900.0)
                .min_inner_size(1280.0, 720.0)
                .center()
                .build()?
                .on_window_event(move |event| {
                    // Only tear down debug/build resources after close is confirmed and window is destroyed.
                    if let tauri::WindowEvent::Destroyed = event {
                        on_destroyed();
                    }
                });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Rust MCU Studio desktop shell");

    app.run(move |_app_handle, event| {
        if let tauri::RunEvent::Exit = event {
            shutdown_once();
        }
    });
}
