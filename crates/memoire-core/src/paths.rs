//! Where the app keeps its own files.

use crate::error::FileError;
use std::path::PathBuf;

const APP_DIR: &str = ".memorie";

pub fn app_dir() -> Result<PathBuf, FileError> {
    Ok(dirs::home_dir()
        .ok_or(FileError::HomeDirNotFound)?
        .join(APP_DIR))
}

pub fn config_path() -> Result<PathBuf, FileError> {
    Ok(app_dir()?.join("config.yaml"))
}
