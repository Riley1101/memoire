//! Files in and out of the app: the ones the writer picks (to import, or
//! to put in a writing), and where an export lands.
//!
//! On the desktop, the system's file picker and the Downloads folder. A
//! browser's picker hands over the files' bytes, not paths: they are put on
//! the app's disk (`memoire_core::disk`) under `/uploads`, and their paths
//! there handed back, so what reads them reads a path either way. An export
//! is written under `/downloads` and given to the browser to download.

use std::path::PathBuf;

/// What the picker hands back: the chosen paths, or `None` if it was closed.
pub type Picked = futures_channel::oneshot::Receiver<gpui::Result<Option<Vec<PathBuf>>>>;

/// The system's file picker, or the browser's.
#[cfg(not(target_family = "wasm"))]
pub fn pick(options: gpui::PathPromptOptions, cx: &gpui::App) -> Picked {
    cx.prompt_for_paths(options)
}

/// Where exports go: Downloads, or home if there's none.
#[cfg(not(target_family = "wasm"))]
pub fn export_dir() -> Result<PathBuf, String> {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| "Could not find a Downloads folder".to_string())
}

/// An export, written: the desktop leaves it where it is.
#[cfg(not(target_family = "wasm"))]
pub fn deliver(_: &std::path::Path) {}

/// Whether a file can be shown in its folder.
pub const CAN_REVEAL: bool = cfg!(not(target_family = "wasm"));

/// Whether the picker can pick a folder: a browser's hands over files.
pub const CAN_PICK_FOLDERS: bool = cfg!(not(target_family = "wasm"));

#[cfg(target_family = "wasm")]
pub use web::*;

#[cfg(target_family = "wasm")]
mod web {
    use super::Picked;
    use gpui::{App, PathPromptOptions};
    use memoire_core::disk;
    use std::cell::{Cell, RefCell};
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::Closure;

    /// Under here, the files the browser's picker hands over.
    pub const UPLOADS: &str = "/uploads";

    thread_local! {
        static PICKS: Cell<u32> = const { Cell::new(0) };
    }

    /// The browser's file picker. A folder can't be picked: a browser hands
    /// over only files.
    pub fn pick(options: PathPromptOptions, _: &App) -> Picked {
        let (sender, receiver) = futures_channel::oneshot::channel();
        let sender = Rc::new(RefCell::new(Some(sender)));
        let answer = {
            let sender = sender.clone();
            move |result: gpui::Result<Option<Vec<PathBuf>>>| {
                if let Some(sender) = sender.borrow_mut().take() {
                    sender.send(result).ok();
                }
            }
        };
        let input = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.create_element("input").ok())
            .and_then(|element| element.dyn_into::<web_sys::HtmlInputElement>().ok());
        let Some(input) = input else {
            answer(Err(anyhow::anyhow!("This browser has no file picker.")));
            return receiver;
        };
        input.set_type("file");
        input.set_multiple(options.multiple);
        let chosen = {
            let input = input.clone();
            let answer = answer.clone();
            Closure::once_into_js(move || {
                let files = input.files();
                wasm_bindgen_futures::spawn_local(async move {
                    let files: Vec<web_sys::File> = files
                        .map(|files| (0..files.length()).filter_map(|i| files.get(i)).collect())
                        .unwrap_or_default();
                    answer(if files.is_empty() {
                        Ok(None)
                    } else {
                        upload(files).await.map(Some)
                    });
                });
            })
        };
        let closed = Closure::once_into_js(move || answer(Ok(None)));
        input
            .add_event_listener_with_callback("change", chosen.unchecked_ref())
            .ok();
        input
            .add_event_listener_with_callback("cancel", closed.unchecked_ref())
            .ok();
        input.click();
        receiver
    }

    /// Files the browser handed over (picked, or dropped on the page), put
    /// on the disk in a folder of their own: their paths there.
    pub async fn upload(files: Vec<web_sys::File>) -> gpui::Result<Vec<PathBuf>> {
        let n = PICKS.get() + 1;
        PICKS.set(n);
        let folder = Path::new(UPLOADS).join(n.to_string());
        disk::create_dir_all(&folder)?;
        let mut paths = Vec::new();
        for file in files {
            let buffer = wasm_bindgen_futures::JsFuture::from(file.array_buffer())
                .await
                .map_err(|_| anyhow::anyhow!("Couldn't read {}", file.name()))?;
            let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
            let path = folder.join(file.name());
            disk::write(&path, bytes)?;
            paths.push(path);
        }
        Ok(paths)
    }

    /// Where exports are written, before the browser downloads them.
    pub fn export_dir() -> Result<PathBuf, String> {
        Ok(PathBuf::from("/downloads"))
    }

    /// An export, written: given to the browser to download, then gone from
    /// the disk, the download being the copy.
    pub fn deliver(path: &Path) {
        if let Err(error) = download(path) {
            web_sys::console::error_1(&format!("memoire: can't download: {error}").into());
        }
        disk::remove_file(path).ok();
    }

    fn download(path: &Path) -> Result<(), String> {
        let bytes = disk::read(path).map_err(|e| e.to_string())?;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes.as_slice()));
        let blob = web_sys::Blob::new_with_u8_array_sequence(&parts)
            .map_err(|_| "the browser refused the file")?;
        let url = web_sys::Url::create_object_url_with_blob(&blob)
            .map_err(|_| "the browser refused the file")?;
        let link = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.create_element("a").ok())
            .and_then(|element| element.dyn_into::<web_sys::HtmlAnchorElement>().ok())
            .ok_or("the page has no document")?;
        link.set_href(&url);
        link.set_download(&name);
        link.click();
        // Once the download has its bytes.
        let revoke = Closure::once_into_js(move || {
            web_sys::Url::revoke_object_url(&url).ok();
        });
        if let Some(window) = web_sys::window() {
            window
                .set_timeout_with_callback_and_timeout_and_arguments_0(
                    revoke.unchecked_ref(),
                    60_000,
                )
                .ok();
        }
        Ok(())
    }
}
