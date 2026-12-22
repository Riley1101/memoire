//! Where the app says what went wrong. It reports problems with
//! `eprintln!`; run from a terminal, they show there. Started any other way
//! (a dock, a start menu, Finder), nothing reads that stream, so it goes to
//! `~/.memorie/logs/memoire.log` instead, which Settings › Storage shows.
//! A panic is written there too, with where it happened, before the app goes.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;

/// Past this the log starts afresh, the old one kept as `memoire.log.1`.
const ROTATE_AT: u64 = 1024 * 1024;

pub fn dir() -> Option<PathBuf> {
    memoire_core::utils::get_app_dir()
        .ok()
        .map(|dir| dir.join("logs"))
}

pub fn file() -> Option<PathBuf> {
    dir().map(|dir| dir.join("memoire.log"))
}

/// Sends what the app reports to the log, unless there's a terminal to
/// read it in, and has a panic say when and where. Call first thing.
pub fn init() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        eprintln!("{} panic", now());
        default(info);
        eprintln!("{}", std::backtrace::Backtrace::force_capture());
    }));

    if std::io::stderr().is_terminal() {
        return;
    }
    let Some(path) = file() else { return };
    if let Err(error) = redirect(&path) {
        eprintln!(
            "memoire-gpui: can't write the log at {}: {error}",
            path.display()
        );
        return;
    }
    eprintln!(
        "\n--- Memoire {} on {} {}, {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        now()
    );
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// Points the process's error stream at the log file, appending.
fn redirect(path: &std::path::Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > ROTATE_AT) {
        std::fs::rename(path, path.with_extension("log.1"))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.flush()?;
    point_stderr_at(file)
}

#[cfg(unix)]
fn point_stderr_at(file: std::fs::File) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: both are open descriptors; dup2 leaves `file`'s own to close.
    if unsafe { libc::dup2(file.as_raw_fd(), libc::STDERR_FILENO) } == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(windows)]
fn point_stderr_at(file: std::fs::File) -> std::io::Result<()> {
    use std::os::windows::io::IntoRawHandle;
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, SetStdHandle};
    // The standard library asks for the handle on every write, so setting
    // it is enough. The handle stays open for the life of the process.
    let handle = file.into_raw_handle();
    // SAFETY: `handle` is an open file handle we own and never close.
    if unsafe { SetStdHandle(STD_ERROR_HANDLE, handle as _) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn point_stderr_at(_: std::fs::File) -> std::io::Result<()> {
    Ok(())
}
