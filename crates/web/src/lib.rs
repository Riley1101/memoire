//! Memoire in a web page: the whole app (home, the library, the codex,
//! settings, each writing's history), drawn by GPUI into a canvas.
//!
//! A browser has no disk, so the library is kept in IndexedDB (`idb.js`):
//! read whole into the app's disk (`memoire_core::disk`) before it starts,
//! and written back as it changes. The app reads and writes paths, as it
//! does on the desktop: the library is at `/library`, its history at
//! `/history`. Its settings are kept in the page's localStorage.
//!
//! ```js
//! import init, { start, openFiles } from "/write/memoire_web.js";
//! await init();
//! await start(el);                    // the app, filling `el`
//! await openFiles([...event.dataTransfer.files]); // as "Open with" would
//! openWriting("On Keeping a Light.md");           // a writing in the library
//! ```
//!
//! Off the web the crate is empty.

#![cfg(target_family = "wasm")]

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use gpui::{AppContext, AsyncApp, Window, WindowHandle, WindowOptions};
use memoire_core::disk;
use memoire_gpui::Shell;
use memoire_gpui::store::Store;
use memoire_gpui::toast::{self, Toast};
use memoire_gpui::{icons, theme};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

const SETTINGS_KEY: &str = "memoire:settings";
const LIBRARY: &str = "/library";
const HISTORY: &str = "/history";
const SAMPLES: [(&str, &str); 5] = [
    ("Welcome.md", include_str!("library/Welcome.md")),
    (
        "On Keeping a Light.md",
        include_str!("library/On Keeping a Light.md"),
    ),
    ("Salt.md", include_str!("library/Salt.md")),
    (
        "Screenplays/The Friday Ferry.md",
        include_str!("library/Screenplays/The Friday Ferry.md"),
    ),
    (
        "Screenplays/The Last Lamp.md",
        include_str!("library/Screenplays/The Last Lamp.md"),
    ),
];

#[wasm_bindgen(module = "/src/idb.js")]
extern "C" {
    #[wasm_bindgen(js_name = claimDisk)]
    async fn claim_disk() -> JsValue;
    #[wasm_bindgen(catch, js_name = loadDisk)]
    async fn load_disk() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = saveDisk)]
    async fn save_disk(changes: js_sys::Array) -> Result<JsValue, JsValue>;
}

thread_local! {
    static APP: RefCell<Option<(AsyncApp, WindowHandle<Shell>)>> = const { RefCell::new(None) };
    static SAVING: Cell<bool> = const { Cell::new(false) };
}

async fn read_disk() -> Result<(), String> {
    let records: js_sys::Array = load_disk()
        .await
        .map_err(|error| format!("Couldn't read the library: {error:?}"))?
        .unchecked_into();
    let field = |record: &JsValue, name: &str| js_sys::Reflect::get(record, &name.into()).ok();
    disk::mount(records.iter().filter_map(|record| {
        let path = field(&record, "path")?.as_string()?;
        let bytes = field(&record, "bytes")
            .filter(|bytes| !bytes.is_null() && !bytes.is_undefined())
            .map(|bytes| js_sys::Uint8Array::new(&bytes).to_vec());
        let modified = field(&record, "modified")
            .and_then(|m| m.as_f64())
            .unwrap_or(0.);
        Some((path, disk::Entry { bytes, modified }))
    }));
    Ok(())
}

fn keep_changes() {
    if SAVING.replace(true) {
        return;
    }
    wasm_bindgen_futures::spawn_local(async {
        SAVING.set(false);
        let changes = js_sys::Array::new();
        let mut paths = Vec::new();
        for change in disk::take_changes() {
            paths.push(change.path.clone());
            let record = js_sys::Object::new();
            let set = |name: &str, value: &JsValue| {
                js_sys::Reflect::set(&record, &name.into(), value).ok();
            };
            set("path", &change.path.into());
            match change.entry {
                Some(entry) => {
                    let bytes = entry.bytes.map_or(JsValue::NULL, |bytes| {
                        js_sys::Uint8Array::from(bytes.as_slice()).into()
                    });
                    set("bytes", &bytes);
                    set("modified", &entry.modified.into());
                }
                None => set("deleted", &true.into()),
            }
            changes.push(&record);
        }
        if changes.length() == 0 {
            return;
        }
        if let Err(error) = save_disk(changes).await {
            disk::not_kept(paths);
            let error = error
                .dyn_ref::<js_sys::Error>()
                .map(|e| String::from(e.message()))
                .or_else(|| error.as_string())
                .unwrap_or_else(|| "The browser wouldn't keep it.".into());
            web_sys::console::error_1(&format!("memoire: can't save: {error}").into());
            if let Some((app, _)) = APP.with_borrow(Clone::clone) {
                app.update(|cx| {
                    toast::show(
                        Toast::error("Couldn't save in this browser").description(error),
                        cx,
                    );
                });
            }
        }
    });
}

fn prepare_disk() -> std::io::Result<()> {
    for scratch in [memoire_gpui::files::UPLOADS, "/downloads"] {
        if disk::is_dir(scratch) {
            disk::remove_dir_all(scratch)?;
        }
    }
    if !disk::exists(LIBRARY) {
        disk::create_dir_all(LIBRARY)?;
        for (name, text) in SAMPLES {
            let path = Path::new(LIBRARY).join(name);
            if let Some(folder) = path.parent() {
                disk::create_dir_all(folder)?;
            }
            disk::write(path, text)?;
        }
    }
    disk::create_dir_all(HISTORY)
}

fn settings() -> Store {
    let storage = web_sys::window().and_then(|window| window.local_storage().ok().flatten());
    let values: BTreeMap<String, String> = storage
        .as_ref()
        .and_then(|storage| storage.get_item(SETTINGS_KEY).ok().flatten())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    Store::new(
        values,
        Rc::new(move |values| {
            if let (Some(storage), Ok(json)) = (&storage, serde_json::to_string(values)) {
                storage.set_item(SETTINGS_KEY, &json).ok();
            }
        }),
    )
}

fn with_shell<R>(
    update: impl FnOnce(&mut Shell, &mut Window, &mut gpui::Context<Shell>) -> R,
) -> Result<R, JsError> {
    let (app, window) = APP
        .with_borrow(Clone::clone)
        .ok_or_else(|| JsError::new("Memoire hasn't started: await start() first."))?;
    app.update(|cx| window.update(cx, update))
        .map_err(|error| JsError::new(&format!("{error:#}")))
}

#[wasm_bindgen]
pub fn start(mount: Option<web_sys::Element>) -> js_sys::Promise {
    wasm_bindgen_futures::future_to_promise(async move {
        if !claim_disk().await.is_truthy() {
            return Err(JsError::new(
                "Memoire is already open in another tab. Close that tab to write here.",
            )
            .into());
        }
        read_disk().await.map_err(|error| JsError::new(&error))?;
        disk::on_change(keep_changes);
        prepare_disk()
            .map_err(|error| JsError::new(&format!("Couldn't open the library: {error}")))?;
        launch(mount).await.map_err(|error| JsError::new(&error))?;
        Ok(JsValue::UNDEFINED)
    })
}

async fn launch(mount: Option<web_sys::Element>) -> Result<(), String> {
    gpui_platform::web_init();
    let (ready, launched) = futures_channel::oneshot::channel::<Result<(), String>>();
    let platform = gpui_platform_web::WebPlatform::new_with_backend_and_font_fallback(
        false,
        gpui_platform_web::WebBackendPreference::Auto,
        gpui_platform_web::CanvasFontFallback::EmojiAndCjk,
    );
    gpui::Application::with_platform(Rc::new(platform))
        .with_assets(icons::Assets)
        .run(move |cx| {
            memoire_gpui::init(
                settings(),
                Some(Path::new(LIBRARY)),
                Some(Path::new(HISTORY)),
                cx,
            );
            cx.text_system()
                .add_fonts(vec![
                    Cow::Borrowed(include_bytes!(
                        "../assets/fonts/noto-sans-symbols2-subset.ttf"
                    )),
                    Cow::Borrowed(include_bytes!("../assets/fonts/noto-sans-math-subset.ttf")),
                ])
                .ok();
            let opened = cx.open_window(WindowOptions::default(), move |window, cx| {
                window
                    .observe_window_appearance(|_, cx| theme::refresh(cx))
                    .detach();
                let shell =
                    cx.new(|cx| Shell::new(Some(LIBRARY.into()), Some(HISTORY.into()), window, cx));
                shell.update(cx, |shell, cx| shell.focus(window, cx));
                shell
            });
            cx.spawn(async move |cx| {
                let result = match opened.await {
                    Ok(window) => {
                        APP.set(Some((cx.clone(), window)));
                        save_when_hidden();
                        mount_canvas(mount.as_ref())
                    }
                    Err(error) => Err(format!("Memoire couldn't open: {error:#}")),
                };
                ready.send(result).ok();
            })
            .detach();
        });
    launched
        .await
        .unwrap_or_else(|_| Err("Memoire stopped before it opened.".into()))
}

fn save_when_hidden() {
    let Some(document) = web_sys::window().and_then(|window| window.document()) else {
        return;
    };
    let save = Closure::<dyn FnMut()>::new({
        let document = document.clone();
        move || {
            if document.visibility_state() == web_sys::VisibilityState::Hidden {
                with_shell(|shell, _, cx| shell.save_writing(cx)).ok();
            }
        }
    });
    document
        .add_event_listener_with_callback("visibilitychange", save.as_ref().unchecked_ref())
        .ok();
    if let Some(window) = web_sys::window() {
        window
            .add_event_listener_with_callback("pagehide", save.as_ref().unchecked_ref())
            .ok();
    }
    save.forget();
}

fn mount_canvas(mount: Option<&web_sys::Element>) -> Result<(), String> {
    let Some(mount) = mount else { return Ok(()) };
    let canvas = web_sys::window()
        .and_then(|window| window.document())
        .and_then(|document| document.query_selector("body > canvas").ok().flatten())
        .ok_or("Memoire's canvas isn't in the page.")?;
    mount
        .append_child(&canvas)
        .map(|_| ())
        .map_err(|_| "Memoire couldn't move its canvas into the page.".to_string())
}

#[wasm_bindgen(js_name = openFiles)]
pub fn open_files(files: Vec<web_sys::File>) -> js_sys::Promise {
    wasm_bindgen_futures::future_to_promise(async move {
        let paths = memoire_gpui::files::upload(files)
            .await
            .map_err(|error| JsError::new(&format!("{error:#}")))?;
        with_shell(|shell, window, cx| shell.open_paths(paths, window, cx))?;
        Ok(JsValue::UNDEFINED)
    })
}

#[wasm_bindgen(js_name = openWriting)]
pub fn open_writing(path: String) -> Result<(), JsError> {
    let path = Path::new(LIBRARY).join(path);
    if !disk::is_file(&path) {
        return Ok(());
    }
    with_shell(|shell, window, cx| shell.open_paths(vec![path], window, cx))
}
