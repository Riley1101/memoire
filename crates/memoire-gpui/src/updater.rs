//! Updates from GitHub Releases, as the Tauri app's `updater.svelte.js` does
//! them: a look shortly after launch and every few hours after, a download in
//! the background, and a toast offering a restart once it's on disk. Nothing
//! installs until the writer says so.
//!
//! The release's `latest.json` stays in the Tauri updater's shape, so installs
//! of the Tauri app can update onto this one. `cargo-packager-updater` reads
//! a manifest of its own, `latest-gpui.json`, keyed by how this copy was
//! installed (see [`target`]). Debian and RPM installs, and builds run from
//! source, don't update themselves.

use cargo_packager_updater::{Config, UpdaterBuilder, semver::Version, url::Url};
use gpui::{App, AsyncApp, Window};
use std::rc::Rc;
use std::time::Duration;

use crate::shell::Shell;
use crate::toast::{self, Toast};

/// The manifest this app's updater reads.
const ENDPOINT: &str =
    "https://github.com/Riley1101/memorie/releases/latest/download/latest-gpui.json";
/// The minisign key releases are signed with: the Tauri app's
/// `plugins.updater.pubkey`, so one key signs both manifests' files.
const PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDY1NTQ2MDdDODlFQUI3REEKUldUYXQrcUpmR0JVWlNVNjNFMHpscVJhaFdFWEtORXdidlVOUHZZY2FVNXFnc2tqd1pIcmtQSGkK";
/// Lets the window and the library settle before the first look.
const FIRST_CHECK: Duration = Duration::from_secs(10);
/// How often a running app looks again.
const RECHECK: Duration = Duration::from_secs(6 * 60 * 60);

/// The manifest key for this install: `<os>-<arch>-<format>`, one per kind
/// of installer, so an MSI install is offered an MSI and an NSIS one NSIS.
/// None where this copy can't replace itself.
fn target() -> Option<String> {
    let arch = std::env::consts::ARCH;
    let format = if cfg!(target_os = "macos") {
        "app"
    } else if cfg!(target_os = "windows") {
        // The NSIS installer puts the app in the user's local app data; the
        // MSI one under Program Files.
        let exe = std::env::current_exe().ok()?;
        let local = dirs::data_local_dir()?;
        if exe.starts_with(local) {
            "nsis"
        } else {
            "wix"
        }
    } else if std::env::var_os("APPIMAGE").is_some() {
        "appimage"
    } else {
        return None;
    };
    let os = std::env::consts::OS;
    Some(format!("{os}-{arch}-{format}"))
}

/// Starts looking for updates. Only release builds do: a debug build isn't
/// a signed release to update from.
pub fn init(cx: &mut App) {
    if cfg!(debug_assertions) {
        return;
    }
    let Some(target) = target() else { return };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(FIRST_CHECK).await;
        loop {
            // Found and downloaded: offered until the writer restarts.
            if check(&target, cx).await {
                return;
            }
            cx.background_executor().timer(RECHECK).await;
        }
    })
    .detach();
}

/// Looks for a newer release and downloads it. Whether one is ready to
/// install. Failures are only logged: a missed check is tried again later.
async fn check(target: &str, cx: &mut AsyncApp) -> bool {
    let target = target.to_string();
    let found = cx
        .background_executor()
        .spawn(async move {
            let config = Config {
                endpoints: vec![Url::parse(ENDPOINT).expect("a valid address")],
                pubkey: PUBKEY.to_string(),
                windows: None,
            };
            let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("a semver version");
            let updater = UpdaterBuilder::new(current, config)
                .target(target)
                .timeout(Duration::from_secs(120))
                .build()
                .map_err(|e| e.to_string())?;
            let Some(update) = updater.check().map_err(|e| e.to_string())? else {
                return Ok(None);
            };
            // Verified against the signature before it's handed back.
            let bytes = update.download().map_err(|e| e.to_string())?;
            Ok::<_, String>(Some((update, bytes)))
        })
        .await;
    let (update, bytes) = match found {
        Ok(Some(found)) => found,
        Ok(None) => return false,
        Err(error) => {
            eprintln!("memoire: update check failed: {error}");
            return false;
        }
    };
    let version = update.version.clone();
    let ready = Rc::new(std::cell::RefCell::new(Some((update, bytes))));
    cx.update(|cx| {
        toast::show(
            Toast::success(format!("Memoire {version} is ready"))
                .description("Restart to finish updating. Your writing is saved.")
                .action("Restart", move |window, cx| {
                    if let Some((update, bytes)) = ready.borrow_mut().take() {
                        install(update, bytes, window, cx);
                    }
                })
                .persistent(),
            cx,
        );
    });
    true
}

/// Saves the open writing, installs the update and starts the new version.
/// On Windows the installer takes over: it ends this process and relaunches
/// the app when it's done.
fn install(
    update: cargo_packager_updater::Update,
    bytes: Vec<u8>,
    window: &mut Window,
    cx: &mut App,
) {
    let shell = window.root::<Shell>().flatten();
    if let Some(shell) = shell
        && shell
            .update(cx, |shell, cx| shell.leave_writing(cx))
            .is_err()
    {
        // The writing couldn't be saved; it stays open with its error.
        return;
    }
    if let Err(error) = update.install(bytes) {
        toast::show(
            Toast::error("The update couldn't be installed").description(error.to_string()),
            cx,
        );
        return;
    }
    // An AppImage runs from a mount that goes with this process: start the
    // file that was just replaced.
    if let Some(appimage) = std::env::var_os("APPIMAGE") {
        cx.set_restart_path(appimage.into());
    }
    cx.restart();
}
