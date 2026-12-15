//! The Tauri shell: the webview's commands and window wiring over
//! `memoire-core`, which holds everything the app actually does.

mod commands;
mod editor;

// The backend's modules, under the names the commands already use.
use memoire_core::{
    codex, config, dropbox, error, export, fs, git, import, memory, prompts, providers, responses,
    search, trash, undotree, utils, workers,
};

use std::sync::Arc;
use tauri::{Emitter, Manager};

/// The shared backend state, as every command receives it.
type AppState = Arc<memoire_core::AppState>;

/// Delivers backend events to the webview under their existing names.
struct WebviewEvents(tauri::AppHandle);

impl memoire_core::EventSink for WebviewEvents {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        let _ = self.0.emit(event, payload);
    }
}

/// How long the exit path waits for the editor to write out unsaved text.
/// Long enough for a large document, short enough that a wedged webview can
/// never hold the window open.
const FLUSH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Asks the frontend to write out anything still sitting in the autosave
/// debounce, and waits for it to confirm. Without this, quitting inside the
/// debounce window loses the last few seconds of typing — and the auto-push
/// below would then commit the stale file.
async fn flush_unsaved(app_handle: &tauri::AppHandle) {
    use tauri::{Emitter, Listener};

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let tx = std::sync::Mutex::new(Some(tx));
    let handler = app_handle.once("memoire://flushed", move |_| {
        if let Ok(mut slot) = tx.lock() {
            if let Some(tx) = slot.take() {
                let _ = tx.send(());
            }
        }
    });

    if app_handle.emit("memoire://flush-before-exit", ()).is_err() {
        app_handle.unlisten(handler);
        return;
    }

    if tokio::time::timeout(FLUSH_TIMEOUT, rx).await.is_err() {
        eprintln!("Editor did not confirm its last save before exit; continuing.");
        app_handle.unlisten(handler);
    }
}

/// Writes out unsaved text, then runs the backend's on-exit sync. Runs when the
/// main window closes, and before an update is installed.
async fn run_exit_tasks(app_handle: &tauri::AppHandle) {
    flush_unsaved(app_handle).await;
    app_handle.state::<AppState>().sync_on_exit().await;
}

/// Runs the on-exit sync ahead of installing an update. The frontend calls this
/// before `install()` because on Windows the installer quits the app at once,
/// skipping the window-close handler.
#[tauri::command]
async fn prepare_for_update(app_handle: tauri::AppHandle) {
    run_exit_tasks(&app_handle).await;
}

/// Relaunches the app so a freshly installed update takes effect.
#[tauri::command]
fn restart_app(app_handle: tauri::AppHandle) {
    app_handle.restart();
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub async fn run() {
    let startup = memoire_core::load_startup().await;

    #[cfg(debug_assertions)]
    let devtools = tauri_plugin_devtools::init();

    let mut startup = Some(startup);

    let mut builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(move |app| {
            let startup = match startup.take().expect("setup runs once") {
                Ok(startup) => startup,
                Err(message) => {
                    // The dialog plugin is up by now, so the writer gets a
                    // reason instead of an icon that bounces and vanishes.
                    eprintln!("Startup failed: {message}");

                    // No state was managed, so the window has nothing to talk
                    // to; close it rather than show an empty frame.
                    if let Some(window) = app.get_webview_window("main") {
                        let _ = window.close();
                    }

                    // `blocking_show` freezes whatever thread it is on, and
                    // setup runs on the main one, so the dialog gets its own.
                    let handle = app.handle().clone();
                    std::thread::spawn(move || {
                        use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
                        handle
                            .dialog()
                            .message(format!("{message}\n\nMemoire cannot start."))
                            .kind(MessageDialogKind::Error)
                            .title("Memoire could not start")
                            .blocking_show();
                        std::process::exit(1);
                    });
                    return Ok(());
                }
            };

            // Keeps the note index current when notes change on disk; the
            // frontend asks for a first pass on startup.
            let events = Arc::new(WebviewEvents(app.handle().clone()));
            let state: AppState = memoire_core::AppState::start(startup, events);
            app.manage(state);
            app.manage(editor::Sessions::default());

            if let Some(window) = app.get_webview_window("main") {
                let app_handle = app.handle().clone();
                let closing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                let window_for_close = window.clone();

                window.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        if closing.swap(true, std::sync::atomic::Ordering::SeqCst) {
                            // Already ran the auto-push check; let this close through.
                            return;
                        }
                        api.prevent_close();

                        let app_handle = app_handle.clone();
                        let window = window_for_close.clone();
                        tauri::async_runtime::spawn(async move {
                            // The push can take seconds on a slow network; let
                            // the window say so instead of just sitting there.
                            let _ = app_handle.emit("memoire://closing", ());

                            run_exit_tasks(&app_handle).await;

                            let _ = window.close();
                        });
                    }
                });
            }

            Ok(())
        });

    #[cfg(debug_assertions)]
    {
        builder = builder.plugin(devtools);
    }

    builder
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            commands::list_recents,
            commands::create_file,
            commands::update_file,
            commands::delete_file,
            commands::rename_file,
            commands::move_file,
            commands::list_binders,
            commands::create_binder,
            commands::rename_binder,
            commands::delete_binder,
            commands::create_folder,
            commands::list_folders,
            commands::delete_folder,
            commands::delete_folder_to_trash,
            commands::list_trash,
            commands::restore_from_trash,
            commands::purge_from_trash,
            commands::empty_trash,
            commands::run_chat,
            commands::cancel_chat,
            commands::read_file,
            commands::read_files,
            commands::get_file_history,
            commands::create_document_context,
            commands::update_text_chunk,
            commands::get_document_context,
            commands::reindex_notes,
            commands::get_index_status,
            commands::get_config,
            commands::set_system_prompt,
            commands::goto_file_version,
            commands::get_file_version,
            commands::undo_file,
            commands::redo_file,
            commands::github_device_start,
            commands::github_device_poll,
            commands::github_logout,
            commands::github_get_user,
            commands::git_status,
            commands::git_set_repo,
            commands::set_auto_push_on_exit,
            commands::set_ai_enabled,
            commands::set_openrouter_model,
            commands::set_openrouter_api_key,
            commands::has_openrouter_api_key,
            commands::clear_openrouter_api_key,
            commands::get_openrouter_models,
            commands::git_pull,
            commands::git_commit_and_push,
            commands::export_manuscript,
            commands::read_compile_settings,
            commands::write_compile_settings,
            commands::search_project,
            commands::replace_in_project,
            commands::import_sources,
            commands::dropbox_start_login,
            commands::dropbox_poll_login,
            commands::dropbox_cancel_login,
            commands::dropbox_logout,
            commands::dropbox_get_account,
            commands::dropbox_set_folder,
            commands::set_dropbox_auto_push_on_exit,
            commands::dropbox_status,
            commands::dropbox_push,
            commands::dropbox_pull,
            commands::set_sync_provider,
            commands::codex_list,
            commands::codex_save,
            commands::codex_delete,
            commands::codex_detect,
            commands::codex_matrix,
            commands::codex_mentions,
            commands::codex_draft,
            prepare_for_update,
            restart_app,
            editor::editor_open,
            editor::editor_open_text,
            editor::editor_apply,
            editor::editor_state,
            editor::editor_copy,
            editor::editor_markdown,
            editor::editor_save,
            editor::editor_rename,
            editor::editor_close,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
