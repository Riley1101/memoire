//! The errors each part of the backend can fail with. Their messages are
//! shown to the user as they are.

use thiserror::Error;

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum FileError {
    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("Could not find your home folder")]
    HomeDirNotFound,

    #[error("Could not read the trash entry: {0}")]
    Metadata(#[from] serde_json::Error),

    #[error("File too large to read ({size} bytes, limit {limit} bytes)")]
    TooLarge { size: u64, limit: u64 },

    #[error("\"{0}\" already exists")]
    AlreadyExists(String),

    #[error("\"{0}\" is not a valid name inside your writing folder")]
    InvalidPath(String),
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ConfigError {
    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("The settings file is not valid YAML: {0}")]
    Yaml(#[from] serde_yaml::Error),

    #[error(transparent)]
    AppDir(#[from] FileError),
}

#[cfg(feature = "desktop")]
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum GitError {
    #[error("Git error: {0}")]
    Git(#[from] git2::Error),

    #[error("Network error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Couldn't reach the saved sign-in: {0}")]
    Keyring(#[from] keyring::Error),

    #[error("GitHub device flow error: {0}")]
    DeviceFlow(String),

    #[error("Could not determine the remote repository's default branch")]
    NoRemoteBranch,

    #[error(
        "GitHub has changes this computer doesn't. Import them under Settings → Cloud sync, then publish again."
    )]
    RemoteAhead,

    #[error("GitHub refused the push: {0}")]
    Refused(String),

    #[error("GitHub API error: {0}")]
    GitHubApi(String),

    #[error("Not signed in to GitHub.")]
    NotSignedIn,

    #[error("Your GitHub sign-in has expired or was revoked. Sign in again.")]
    Unauthorized,

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[cfg(feature = "desktop")]
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum DropboxError {
    #[error("Network error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("Couldn't reach the saved sign-in: {0}")]
    Keyring(#[from] keyring::Error),

    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error(transparent)]
    File(#[from] FileError),

    #[error("Not connected to Dropbox")]
    NotLoggedIn,

    #[error("This build has no Dropbox app key: rebuild with DROPBOX_APP_KEY set")]
    NoAppKey,

    #[error("Dropbox login error: {0}")]
    Auth(String),

    #[error("Could not listen for the Dropbox login redirect: {0}")]
    Loopback(String),

    #[error("Dropbox API error: {0}")]
    Api(String),

    #[error("A newer Memoire saved your library to Dropbox. Update Memoire, then sync again.")]
    Newer,
}

#[cfg(feature = "desktop")]
#[derive(Error, Debug)]
#[non_exhaustive]
pub enum BackupError {
    #[error(transparent)]
    Io(#[from] std::io::Error),

    #[error("Couldn't write the backup: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("{} has a name that can't be put in a backup. Rename it and try again.", .0.display())]
    Name(std::path::PathBuf),

    #[error("That isn't a Memoire backup.")]
    NotBackup,

    #[error("This backup is damaged and can't be restored.")]
    Damaged,

    #[error(
        "The restore stopped partway ({0}). What you had is in the newest “before restore” backup."
    )]
    Unfinished(std::io::Error),

    #[error("This backup was made by a newer Memoire. Update, then restore it.")]
    Newer,
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum CodexError {
    #[error("\"{name}\" is reserved for {used_for}. Choose another name for this folder.")]
    Reserved {
        name: &'static str,
        used_for: &'static str,
    },

    #[error("\"{0}\" is not a valid path")]
    InvalidPath(String),

    #[error("\"{0}\" is not a binder")]
    NotBinder(String),

    #[error("A codex entry needs a name")]
    Unnamed,

    #[error("\"{0}\" is not a codex entry")]
    NotEntry(String),

    #[error("\"{0}\" is already in the codex")]
    AlreadyExists(String),

    #[error(transparent)]
    File(#[from] FileError),

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ExportError {
    #[error("Invalid writing name: {0}")]
    InvalidName(String),

    #[error("Invalid binder: {0}")]
    InvalidBinder(String),

    #[error("No binder named \"{0}\"")]
    NoBinder(String),

    #[error("Every writing was left out by the status filter.")]
    NothingToExport,

    #[error("Compile settings must be an object")]
    SettingsNotObject,

    #[error("Could not read {}: {source}", path.display())]
    Read {
        path: std::path::PathBuf,
        source: std::io::Error,
    },

    #[error("Could not write {}: {source}", path.display())]
    Write {
        path: std::path::PathBuf,
        source: std::io::Error,
    },

    #[error(transparent)]
    Json(#[from] serde_json::Error),

    #[error("EPUB error: {0}")]
    Epub(String),

    #[error("DOCX error: {0}")]
    Docx(String),

    #[error("{0}")]
    Pdf(String),
}

impl ExportError {
    pub(crate) fn read(path: &std::path::Path) -> impl FnOnce(std::io::Error) -> Self {
        |source| Self::Read {
            path: path.to_owned(),
            source,
        }
    }

    pub(crate) fn write(path: &std::path::Path) -> impl FnOnce(std::io::Error) -> Self {
        |source| Self::Write {
            path: path.to_owned(),
            source,
        }
    }
}

#[derive(Error, Debug)]
#[non_exhaustive]
pub enum ImportError {
    #[error("Could not {action} {}: {source}", path.display())]
    Io {
        action: &'static str,
        path: std::path::PathBuf,
        source: std::io::Error,
    },

    #[error("Unreadable Word document: {0}")]
    Docx(String),

    #[error("{0} is not a Word document")]
    NotWord(String),

    #[error("{0} couldn't be read. It may be damaged, or not a PDF.")]
    Pdf(String),

    #[error("{0} is protected with a password. Save a copy without one and import that.")]
    PdfLocked(String),

    #[error("{0} has no text in it. It may be a scan, which is a picture of the page.")]
    PdfNoText(String),

    #[error("{0} doesn't say which letters its text is made of, so it can't be imported.")]
    PdfGarbled(String),

    #[error("Unreadable Scrivener project: {0}")]
    Scrivener(String),

    #[error("{} has no .scrivx file; is it a Scrivener project?", .0.display())]
    NoScrivx(std::path::PathBuf),

    #[error("{0} isn't a format Memoire can import.")]
    Unsupported(String),

    #[error("Invalid destination: {0}")]
    InvalidDestination(String),
}

impl ImportError {
    pub(crate) fn io(
        action: &'static str,
        path: impl AsRef<std::path::Path>,
    ) -> impl FnOnce(std::io::Error) -> Self {
        move |source| Self::Io {
            action,
            path: path.as_ref().to_owned(),
            source,
        }
    }
}
