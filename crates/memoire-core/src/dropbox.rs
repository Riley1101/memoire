//! Dropbox sync for the content directory.
//!
//! Mirrors the GitHub flow in `git.rs`: log in once, point at a folder, then
//! push/pull on demand (plus an auto-push when the app closes). Auth is OAuth2
//! with PKCE — no client secret is baked into the binary — and the long-lived
//! refresh token is kept by [`crate::secret`], never in `config.yaml`.
//!
//! Files are compared by Dropbox's own `content_hash`, so a push or pull only
//! moves the files that actually differ. Only `.md` files under the content
//! directory participate, matching what the rest of the app treats as writing,
//! and the pictures in binders' `Images` folders that writings show.
//!
//! Nothing is lost to a sync. What a pull takes away goes to the trash, and a
//! file changed on both sides is saved beside the writer's own under a name
//! nothing has. A push that finds most of the library missing takes it for an
//! accident ([`Missing`]): it leaves those files in Dropbox and forgets it had
//! synced them, so the next pull brings them back. A file that only moved is
//! known by its contents and isn't counted as missing.

use crate::error::DropboxError;
use crate::library::{conflict_name, discover_files};
use crate::secret::Secret;
use crate::trash::{TrashKind, send_alone_to_trash};
use crate::url::{percent_decode, percent_encode};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write as IoWrite};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const DROPBOX_APP_KEY: &str = match option_env!("DROPBOX_APP_KEY") {
    Some(key) => key,
    None => "",
};

const REDIRECT_PORT: u16 = 53682;
const REDIRECT_URI: &str = "http://localhost:53682/";

const AUTH_TIMEOUT: Duration = Duration::from_secs(300);

const MANY_MISSING: usize = 10;

const HASH_BLOCK: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct DropboxAccount {
    pub account_id: String,
    pub name: String,
    pub email: Option<String>,
    pub photo_url: Option<String>,
}

#[derive(Debug)]
pub struct DropboxAuthStart {
    pub auth_url: String,
}

#[derive(Debug)]
pub enum AuthPollResult {
    Pending,
    Success { account: DropboxAccount },
    Expired,
    Error { message: String },
}

#[derive(Debug)]
pub struct DropboxFileStatus {
    pub path: String,
    pub change: Change,
}

#[derive(Debug, Default)]
pub struct SyncResult {
    pub uploaded: u32,
    pub downloaded: u32,
    pub conflicts: u32,
    pub deleted: u32,
    pub held: u32,
}

struct PendingAuth {
    receiver: Receiver<Result<String, String>>,
    verifier: String,
    started: Instant,
    cancelled: Arc<AtomicBool>,
}

impl Drop for PendingAuth {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
}

static PENDING_AUTH: Mutex<Option<PendingAuth>> = Mutex::new(None);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

static ACCESS_TOKEN: Mutex<Option<(String, Instant)>> = Mutex::new(None);

static REFRESH_TOKEN: Secret = Secret::new("dropbox_refresh_token");

fn load_refresh_token() -> Result<Option<String>, DropboxError> {
    Ok(REFRESH_TOKEN.load()?)
}

pub fn clear_refresh_token() -> Result<(), DropboxError> {
    *lock(&ACCESS_TOKEN) = None;
    clear_sync_state();
    Ok(REFRESH_TOKEN.clear()?)
}

fn app_key() -> Result<&'static str, DropboxError> {
    if DROPBOX_APP_KEY.is_empty() {
        return Err(DropboxError::NoAppKey);
    }
    Ok(DROPBOX_APP_KEY)
}

fn base64_url_nopad(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        let indices = [n >> 18 & 63, n >> 12 & 63, n >> 6 & 63, n & 63];
        for (i, index) in indices.iter().enumerate() {
            if i <= chunk.len() {
                out.push(ALPHABET[*index as usize] as char);
            }
        }
    }
    out
}

fn new_code_verifier() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn code_challenge(verifier: &str) -> String {
    base64_url_nopad(&Sha256::digest(verifier.as_bytes()))
}

pub fn start_login() -> Result<DropboxAuthStart, DropboxError> {
    let app_key = app_key()?;

    lock(&PENDING_AUTH).take();
    let listener = bind_loopback()?;

    let verifier = new_code_verifier();
    let challenge = code_challenge(&verifier);
    let state = uuid::Uuid::new_v4().simple().to_string();

    let (sender, receiver) = mpsc::channel();
    let expected_state = state.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let thread_cancelled = cancelled.clone();

    std::thread::spawn(move || {
        let result = wait_for_redirect(listener, &expected_state, &thread_cancelled);
        let _ = sender.send(result);
    });

    *lock(&PENDING_AUTH) = Some(PendingAuth {
        receiver,
        verifier,
        started: Instant::now(),
        cancelled,
    });

    let auth_url = format!(
        "https://www.dropbox.com/oauth2/authorize?client_id={}&response_type=code\
         &code_challenge={}&code_challenge_method=S256&token_access_type=offline\
         &redirect_uri={}&state={}",
        percent_encode(app_key),
        percent_encode(&challenge),
        percent_encode(REDIRECT_URI),
        percent_encode(&state),
    );

    Ok(DropboxAuthStart { auth_url })
}

fn bind_loopback() -> Result<TcpListener, DropboxError> {
    let mut attempts = 0;
    loop {
        match TcpListener::bind(("127.0.0.1", REDIRECT_PORT)) {
            Ok(listener) => return Ok(listener),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse && attempts < 10 => {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => {
                return Err(DropboxError::Loopback(format!(
                    "port {REDIRECT_PORT} unavailable: {e}"
                )));
            }
        }
    }
}

fn wait_for_redirect(
    listener: TcpListener,
    expected_state: &str,
    cancelled: &AtomicBool,
) -> Result<String, String> {
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("could not configure loopback listener: {e}"))?;

    let deadline = Instant::now() + AUTH_TIMEOUT;

    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Err("cancelled".to_string());
        }
        if Instant::now() > deadline {
            return Err("timeout".to_string());
        }

        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            Err(e) => return Err(format!("loopback accept failed: {e}")),
        };

        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));

        let mut request_line = String::new();
        if BufReader::new(&stream)
            .read_line(&mut request_line)
            .is_err()
        {
            continue;
        }

        let target = request_line
            .split_whitespace()
            .nth(1)
            .unwrap_or("/")
            .to_string();
        let params = query_params(&target);

        if let Some(error) = params.get("error") {
            respond(&mut stream, "Login failed. You can close this window.");
            return Err(error.clone());
        }

        let Some(code) = params.get("code") else {
            respond(&mut stream, "Waiting for Dropbox…");
            continue;
        };

        if params.get("state").map(String::as_str) != Some(expected_state) {
            respond(&mut stream, "Login failed. You can close this window.");
            return Err(
                "state mismatch — the login response did not match this request".to_string(),
            );
        }

        respond(
            &mut stream,
            "Memoire is connected to Dropbox. You can close this window.",
        );
        return Ok(code.clone());
    }
}

fn respond(stream: &mut std::net::TcpStream, message: &str) {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Memoire</title>\
         <body style=\"font-family:system-ui;padding:3rem;text-align:center\">{message}</body>"
    );
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn query_params(target: &str) -> HashMap<String, String> {
    let Some((_, query)) = target.split_once('?') else {
        return HashMap::new();
    };

    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(key, value)| (key.to_string(), percent_decode(&value.replace('+', " "))))
        .collect()
}

pub async fn poll_login() -> Result<AuthPollResult, DropboxError> {
    let (code, verifier) = {
        let mut pending = lock(&PENDING_AUTH);
        let Some(auth) = pending.as_mut() else {
            return Ok(AuthPollResult::Error {
                message: "No Dropbox login in progress".to_string(),
            });
        };

        match auth.receiver.try_recv() {
            Ok(Ok(code)) => {
                let verifier = auth.verifier.clone();
                *pending = None;
                (code, verifier)
            }
            Ok(Err(message)) => {
                *pending = None;
                return Ok(if message == "timeout" {
                    AuthPollResult::Expired
                } else {
                    AuthPollResult::Error { message }
                });
            }
            Err(TryRecvError::Empty) => {
                if auth.started.elapsed() > AUTH_TIMEOUT {
                    *pending = None;
                    return Ok(AuthPollResult::Expired);
                }
                return Ok(AuthPollResult::Pending);
            }
            Err(TryRecvError::Disconnected) => {
                *pending = None;
                return Ok(AuthPollResult::Error {
                    message: "Dropbox login was interrupted".to_string(),
                });
            }
        }
    };

    let token = exchange_code(&code, &verifier).await?;
    REFRESH_TOKEN.save(&token.refresh_token)?;
    cache_access_token(&token.access_token, token.expires_in);

    let account = fetch_account(&token.access_token).await?;
    Ok(AuthPollResult::Success { account })
}

pub fn cancel_login() {
    *lock(&PENDING_AUTH) = None;
}

struct TokenResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

async fn exchange_code(code: &str, verifier: &str) -> Result<TokenResponse, DropboxError> {
    let app_key = app_key()?;
    let client = reqwest::Client::new();

    let res: serde_json::Value = client
        .post("https://api.dropboxapi.com/oauth2/token")
        .form(&[
            ("code", code),
            ("grant_type", "authorization_code"),
            ("client_id", app_key),
            ("code_verifier", verifier),
            ("redirect_uri", REDIRECT_URI),
        ])
        .send()
        .await?
        .json()
        .await?;

    if let Some(error) = res.get("error_description").and_then(|v| v.as_str()) {
        return Err(DropboxError::Auth(error.to_string()));
    }

    let refresh_token = res["refresh_token"]
        .as_str()
        .ok_or_else(|| DropboxError::Auth("response had no refresh token".to_string()))?
        .to_string();

    Ok(TokenResponse {
        access_token: res["access_token"].as_str().unwrap_or_default().to_string(),
        refresh_token,
        expires_in: res["expires_in"].as_u64().unwrap_or(14400),
    })
}

fn cache_access_token(token: &str, expires_in: u64) {
    let ttl = Duration::from_secs(expires_in.saturating_sub(60).max(60));
    *lock(&ACCESS_TOKEN) = Some((token.to_string(), Instant::now() + ttl));
}

async fn access_token() -> Result<String, DropboxError> {
    if let Some((token, expires_at)) = lock(&ACCESS_TOKEN).as_ref()
        && Instant::now() < *expires_at
    {
        return Ok(token.clone());
    }

    let refresh_token = load_refresh_token()?.ok_or(DropboxError::NotLoggedIn)?;
    let app_key = app_key()?;

    let res: serde_json::Value = reqwest::Client::new()
        .post("https://api.dropboxapi.com/oauth2/token")
        .form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.as_str()),
            ("client_id", app_key),
        ])
        .send()
        .await?
        .json()
        .await?;

    let Some(token) = res["access_token"].as_str() else {
        let message = res["error_description"]
            .as_str()
            .unwrap_or("could not refresh the Dropbox session")
            .to_string();
        return Err(DropboxError::Auth(message));
    };

    cache_access_token(token, res["expires_in"].as_u64().unwrap_or(14400));
    Ok(token.to_string())
}

async fn fetch_account(token: &str) -> Result<DropboxAccount, DropboxError> {
    let response = reqwest::Client::new()
        .post("https://api.dropboxapi.com/2/users/get_current_account")
        .header("Authorization", format!("Bearer {token}"))
        .send()
        .await?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(DropboxError::Api(format!("{status}: {body}")));
    }

    let res: serde_json::Value = response.json().await?;

    Ok(DropboxAccount {
        account_id: res["account_id"].as_str().unwrap_or_default().to_string(),
        name: res["name"]["display_name"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        email: res["email"].as_str().map(std::string::ToString::to_string),
        photo_url: res["profile_photo_url"]
            .as_str()
            .map(std::string::ToString::to_string),
    })
}

pub async fn current_account() -> Result<Option<DropboxAccount>, DropboxError> {
    let token = match access_token().await {
        Ok(token) => token,
        Err(DropboxError::NotLoggedIn) => return Ok(None),
        Err(e) => return Err(e),
    };
    Ok(Some(fetch_account(&token).await?))
}

async fn rpc(endpoint: &str, body: serde_json::Value) -> Result<serde_json::Value, DropboxError> {
    let token = access_token().await?;

    let response = reqwest::Client::new()
        .post(format!("https://api.dropboxapi.com/2/{endpoint}"))
        .header("Authorization", format!("Bearer {token}"))
        .json(&body)
        .send()
        .await?;

    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(DropboxError::Api(format!("{status}: {text}")));
    }

    Ok(response.json().await?)
}

fn ascii_escape_json(value: &serde_json::Value) -> String {
    let mut out = String::new();

    for c in value.to_string().chars() {
        if c.is_ascii() {
            out.push(c);
            continue;
        }

        let mut units = [0u16; 2];
        for unit in c.encode_utf16(&mut units) {
            out.push_str(&format!("\\u{unit:04x}"));
        }
    }

    out
}

async fn upload(remote_path: &str, contents: Vec<u8>) -> Result<(), DropboxError> {
    let token = access_token().await?;
    let arg = serde_json::json!({
        "path": remote_path,
        "mode": "overwrite",
        "autorename": false,
        "mute": true,
    });

    let response = reqwest::Client::new()
        .post("https://content.dropboxapi.com/2/files/upload")
        .header("Authorization", format!("Bearer {token}"))
        .header("Dropbox-API-Arg", ascii_escape_json(&arg))
        .header("Content-Type", "application/octet-stream")
        .body(contents)
        .send()
        .await?;

    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(DropboxError::Api(format!(
            "upload {remote_path} — {status}: {text}"
        )));
    }

    Ok(())
}

async fn download(remote_path: &str) -> Result<Vec<u8>, DropboxError> {
    let token = access_token().await?;
    let arg = serde_json::json!({ "path": remote_path });

    let response = reqwest::Client::new()
        .post("https://content.dropboxapi.com/2/files/download")
        .header("Authorization", format!("Bearer {token}"))
        .header("Dropbox-API-Arg", ascii_escape_json(&arg))
        .send()
        .await?;

    if !response.status().is_success() {
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        return Err(DropboxError::Api(format!(
            "download {remote_path} — {status}: {text}"
        )));
    }

    Ok(response.bytes().await?.to_vec())
}

pub fn normalize_folder(folder: &str) -> String {
    let trimmed = folder.trim().trim_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("/{trimmed}")
    }
}

async fn delete_remote(remote_path: &str) -> Result<(), DropboxError> {
    rpc(
        "files/delete_v2",
        serde_json::json!({ "path": remote_path }),
    )
    .await?;
    Ok(())
}

fn remote_path(folder: &str, relative: &str) -> String {
    format!("{}/{}", normalize_folder(folder), relative)
}

fn content_hash(bytes: &[u8]) -> String {
    let mut concatenated = Vec::new();
    for block in bytes.chunks(HASH_BLOCK) {
        concatenated.extend_from_slice(&Sha256::digest(block));
    }
    hex::encode(Sha256::digest(&concatenated))
}

fn local_index(content_dir: &Path) -> Result<HashMap<String, (PathBuf, String)>, DropboxError> {
    let mut index = HashMap::new();

    for file in discover_files(content_dir)? {
        let bytes = std::fs::read(&file.path)?;
        index.insert(file.name.clone(), (file.path, content_hash(&bytes)));
    }
    for (name, path) in crate::images::list(content_dir)? {
        let bytes = std::fs::read(&path)?;
        index.insert(name, (path, content_hash(&bytes)));
    }

    Ok(index)
}

async fn remote_index(folder: &str) -> Result<HashMap<String, (String, String)>, DropboxError> {
    let root = normalize_folder(folder);
    let mut index = HashMap::new();

    let mut page = match rpc(
        "files/list_folder",
        serde_json::json!({ "path": root, "recursive": true }),
    )
    .await
    {
        Ok(page) => page,
        Err(DropboxError::Api(ref message)) if message.contains("path/not_found") => {
            return Ok(index);
        }
        Err(e) => return Err(e),
    };

    loop {
        for entry in page["entries"].as_array().into_iter().flatten() {
            if entry[".tag"].as_str() != Some("file") {
                continue;
            }

            let path = entry["path_display"]
                .as_str()
                .unwrap_or_default()
                .to_string();
            let hash = entry["content_hash"]
                .as_str()
                .unwrap_or_default()
                .to_string();

            let Some(relative) = path.strip_prefix(&format!("{root}/")) else {
                continue;
            };

            if !relative.ends_with(".md") && !crate::images::is_image_name(relative) {
                continue;
            }

            index.insert(relative.to_string(), (path, hash));
        }

        if !page["has_more"].as_bool().unwrap_or(false) {
            break;
        }

        let cursor = page["cursor"].as_str().unwrap_or_default().to_string();
        page = rpc(
            "files/list_folder/continue",
            serde_json::json!({ "cursor": cursor }),
        )
        .await?;
    }

    Ok(index)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    InSync,
    LocalNew,
    LocalModified,
    RemoteNew,
    RemoteModified,
    LocalDeleted,
    RemoteDeleted,
    Conflict,
}

impl Change {
    pub fn label(self) -> &'static str {
        match self {
            Self::InSync => "in sync",
            Self::LocalNew => "local new",
            Self::LocalModified => "local modified",
            Self::RemoteNew => "remote new",
            Self::RemoteModified => "remote modified",
            Self::LocalDeleted => "local deleted",
            Self::RemoteDeleted => "remote deleted",
            Self::Conflict => "conflict",
        }
    }

    pub fn is_pushed(self) -> bool {
        matches!(
            self,
            Self::LocalNew | Self::LocalModified | Self::LocalDeleted
        )
    }
}

fn classify(local: Option<&str>, remote: Option<&str>, base: Option<&str>) -> Change {
    match (local, remote) {
        (Some(l), Some(r)) if l == r => Change::InSync,
        (Some(l), None) if base == Some(l) => Change::RemoteDeleted,
        (None, Some(r)) if base == Some(r) => Change::LocalDeleted,
        (Some(_), None) => Change::LocalNew,
        (None, Some(_)) => Change::RemoteNew,
        (Some(l), Some(r)) => match base {
            Some(b) if b == r => Change::LocalModified,
            Some(b) if b == l => Change::RemoteModified,
            _ => Change::Conflict,
        },
        (None, None) => Change::InSync,
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct SyncState {
    content_dir: PathBuf,
    folder: String,
    files: HashMap<String, String>,
}

fn sync_state_path() -> Result<PathBuf, DropboxError> {
    Ok(crate::paths::app_dir()?.join("dropbox_sync.json"))
}

fn load_base(content_dir: &Path, folder: &str) -> HashMap<String, String> {
    let Ok(path) = sync_state_path() else {
        return HashMap::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    match serde_json::from_str::<SyncState>(&text) {
        Ok(state)
            if state.content_dir == content_dir && state.folder == normalize_folder(folder) =>
        {
            state.files
        }
        _ => HashMap::new(),
    }
}

fn save_base(
    content_dir: &Path,
    folder: &str,
    files: HashMap<String, String>,
) -> Result<(), DropboxError> {
    let state = SyncState {
        content_dir: content_dir.to_path_buf(),
        folder: normalize_folder(folder),
        files,
    };
    let text = serde_json::to_string(&state)
        .map_err(|e| DropboxError::Api(format!("could not record sync state: {e}")))?;
    std::fs::write(sync_state_path()?, text)?;
    Ok(())
}

fn clear_sync_state() {
    if let Ok(path) = sync_state_path() {
        let _ = std::fs::remove_file(path);
    }
}

async fn sync_inputs(
    content_dir: &Path,
    folder: &str,
) -> Result<
    (
        HashMap<String, (PathBuf, String)>,
        HashMap<String, (String, String)>,
        HashMap<String, String>,
    ),
    DropboxError,
> {
    let local = local_index(content_dir)?;
    let remote = remote_index(folder).await?;
    let mut base = load_base(content_dir, folder);
    base.retain(|relative, _| local.contains_key(relative) || remote.contains_key(relative));
    Ok((local, remote, base))
}

pub async fn status(
    content_dir: &Path,
    folder: &str,
) -> Result<Vec<DropboxFileStatus>, DropboxError> {
    let (local, remote, base) = sync_inputs(content_dir, folder).await?;

    let mut paths: Vec<&String> = local.keys().chain(remote.keys()).collect();
    paths.sort();
    paths.dedup();

    Ok(paths
        .into_iter()
        .filter_map(|relative| {
            let change = classify(
                local.get(relative).map(|(_, hash)| hash.as_str()),
                remote.get(relative).map(|(_, hash)| hash.as_str()),
                base.get(relative).map(String::as_str),
            );
            (change != Change::InSync).then(|| DropboxFileStatus {
                path: relative.clone(),
                change,
            })
        })
        .collect())
}

async fn upload_file(path: &Path, remote: &str) -> Result<String, DropboxError> {
    let bytes = std::fs::read(path)?;
    let hash = content_hash(&bytes);
    upload(remote, bytes).await?;
    Ok(hash)
}

async fn download_file(remote: &str, destination: &Path) -> Result<String, DropboxError> {
    let bytes = download(remote).await?;
    if let Some(parent) = destination.parent() {
        std::fs::create_dir_all(parent)?;
    }
    crate::disk::write_atomic(destination, &bytes)?;
    Ok(content_hash(&bytes))
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Missing {
    deleted: Vec<String>,
    held: Vec<String>,
}

impl Missing {
    fn find(
        local: &HashMap<String, (PathBuf, String)>,
        remote: &HashMap<String, (String, String)>,
        base: &HashMap<String, String>,
    ) -> Self {
        let here: HashSet<&str> = local.values().map(|(_, hash)| hash.as_str()).collect();
        let (moved, lost): (Vec<_>, Vec<_>) = remote
            .iter()
            .filter(|(relative, (_, hash))| {
                !local.contains_key(*relative)
                    && classify(None, Some(hash), base.get(*relative).map(String::as_str))
                        == Change::LocalDeleted
            })
            .partition(|(_, (_, hash))| here.contains(hash.as_str()));
        let accident = local.is_empty()
            || (lost.len() > 1 && lost.len() == base.len())
            || (lost.len() >= MANY_MISSING && lost.len() * 2 > base.len());
        let names = |files: Vec<(&String, _)>| -> Vec<String> {
            let mut names: Vec<String> = files.into_iter().map(|(name, _)| name.clone()).collect();
            names.sort();
            names
        };
        let (mut deleted, lost) = (names(moved), names(lost));
        if accident {
            return Self {
                deleted,
                held: lost,
            };
        }
        deleted.extend(lost);
        Self {
            deleted,
            held: Vec::new(),
        }
    }
}

pub async fn push(content_dir: &Path, folder: &str) -> Result<SyncResult, DropboxError> {
    let (local, remote, mut base) = sync_inputs(content_dir, folder).await?;
    let missing = Missing::find(&local, &remote, &base);
    let mut result = SyncResult::default();
    let mut failure = None;

    for (relative, (path, local_hash)) in &local {
        let change = classify(
            Some(local_hash),
            remote.get(relative).map(|(_, hash)| hash.as_str()),
            base.get(relative).map(String::as_str),
        );

        match change {
            Change::InSync => {
                base.insert(relative.clone(), local_hash.clone());
            }
            Change::LocalNew | Change::LocalModified => {
                match upload_file(path, &remote_path(folder, relative)).await {
                    Ok(hash) => {
                        base.insert(relative.clone(), hash);
                        result.uploaded += 1;
                    }
                    Err(e) => {
                        failure = Some(e);
                        break;
                    }
                }
            }
            Change::Conflict => result.conflicts += 1,
            Change::RemoteNew | Change::RemoteModified | Change::RemoteDeleted => {}
            Change::LocalDeleted => {}
        }
    }

    if failure.is_none() {
        for relative in &missing.held {
            base.remove(relative);
            result.held += 1;
        }
        for relative in &missing.deleted {
            match delete_remote(&remote[relative].0).await {
                Ok(()) => {
                    base.remove(relative);
                    result.deleted += 1;
                }
                Err(e) => {
                    failure = Some(e);
                    break;
                }
            }
        }
    }

    save_base(content_dir, folder, base)?;
    failure.map_or(Ok(result), Err)
}

pub async fn pull(content_dir: &Path, folder: &str) -> Result<SyncResult, DropboxError> {
    let (local, remote, mut base) = sync_inputs(content_dir, folder).await?;
    let mut result = SyncResult::default();
    let mut failure = None;

    for (relative, (path, remote_hash)) in &remote {
        let change = classify(
            local.get(relative).map(|(_, hash)| hash.as_str()),
            Some(remote_hash),
            base.get(relative).map(String::as_str),
        );

        let destination = match change {
            Change::InSync => {
                base.insert(relative.clone(), remote_hash.clone());
                continue;
            }
            Change::RemoteNew | Change::RemoteModified => content_dir.join(relative),
            Change::Conflict => content_dir.join(conflict_name(relative, "Dropbox", |name| {
                remote.contains_key(name) || content_dir.join(name).exists()
            })),
            Change::LocalNew | Change::LocalModified | Change::LocalDeleted => continue,
            Change::RemoteDeleted => continue,
        };

        match download_file(path, &destination).await {
            Ok(hash) => {
                base.insert(relative.clone(), hash);
                if change == Change::Conflict {
                    result.conflicts += 1;
                } else {
                    result.downloaded += 1;
                }
            }
            Err(e) => {
                failure = Some(e);
                break;
            }
        }
    }

    if failure.is_none() {
        for (relative, (_, local_hash)) in &local {
            if remote.contains_key(relative) {
                continue;
            }
            if classify(
                Some(local_hash),
                None,
                base.get(relative).map(String::as_str),
            ) != Change::RemoteDeleted
            {
                continue;
            }
            match send_alone_to_trash(content_dir, relative, TrashKind::File) {
                Ok(_) => {
                    base.remove(relative);
                    result.deleted += 1;
                }
                Err(e) => {
                    failure = Some(e.into());
                    break;
                }
            }
        }
    }

    save_base(content_dir, folder, base)?;
    failure.map_or(Ok(result), Err)
}

#[cfg(test)]
mod dropbox_tests {
    use super::*;

    #[test]
    fn content_hash_matches_dropbox_reference() {
        let expected = hex::encode(Sha256::digest(Sha256::digest(b"hello")));
        assert_eq!(content_hash(b"hello"), expected);
    }

    #[test]
    fn content_hash_blocks_are_concatenated() {
        let bytes = vec![7u8; HASH_BLOCK + 10];
        let mut concatenated = Vec::new();
        concatenated.extend_from_slice(&Sha256::digest(&bytes[..HASH_BLOCK]));
        concatenated.extend_from_slice(&Sha256::digest(&bytes[HASH_BLOCK..]));

        assert_eq!(
            content_hash(&bytes),
            hex::encode(Sha256::digest(&concatenated))
        );
    }

    #[test]
    fn base64_url_has_no_padding_and_is_url_safe() {
        assert_eq!(base64_url_nopad(b""), "");
        assert_eq!(base64_url_nopad(b"f"), "Zg");
        assert_eq!(base64_url_nopad(b"fo"), "Zm8");
        assert_eq!(base64_url_nopad(b"foo"), "Zm9v");
        assert_eq!(base64_url_nopad(b"foob"), "Zm9vYg");
        assert_eq!(base64_url_nopad(&[251, 255, 190]), "-_--");
    }

    #[test]
    fn code_challenge_is_sha256_of_verifier() {
        let verifier = "abc123";
        assert_eq!(
            code_challenge(verifier),
            base64_url_nopad(&Sha256::digest(verifier.as_bytes()))
        );
    }

    #[test]
    fn folders_normalize_to_a_dropbox_path() {
        assert_eq!(normalize_folder("Memoire"), "/Memoire");
        assert_eq!(normalize_folder("/Memoire/"), "/Memoire");
        assert_eq!(normalize_folder("  /Apps/Memoire  "), "/Apps/Memoire");
        assert_eq!(normalize_folder("/"), "");
        assert_eq!(normalize_folder(""), "");
    }

    #[test]
    fn remote_paths_join_folder_and_relative_path() {
        assert_eq!(
            remote_path("Memoire", "Novel/Chapter 1.md"),
            "/Memoire/Novel/Chapter 1.md"
        );
        assert_eq!(remote_path("", "Note.md"), "/Note.md");
    }

    #[test]
    fn query_params_are_parsed_and_decoded() {
        let params = query_params("/?code=abc%2Fdef&state=xyz");
        assert_eq!(params.get("code").unwrap(), "abc/def");
        assert_eq!(params.get("state").unwrap(), "xyz");
        assert!(query_params("/favicon.ico").is_empty());
    }

    #[test]
    fn classify_uses_last_sync_to_tell_which_side_moved() {
        assert_eq!(classify(Some("a"), Some("a"), None), Change::InSync);
        assert_eq!(classify(Some("a"), None, None), Change::LocalNew);
        assert_eq!(classify(None, Some("a"), None), Change::RemoteNew);
        assert_eq!(
            classify(Some("b"), Some("a"), Some("a")),
            Change::LocalModified
        );
        assert_eq!(
            classify(Some("a"), Some("b"), Some("a")),
            Change::RemoteModified
        );
    }

    #[test]
    fn classify_detects_deletes_only_when_other_side_is_unchanged() {
        assert_eq!(classify(None, Some("a"), Some("a")), Change::LocalDeleted);
        assert_eq!(classify(Some("a"), None, Some("a")), Change::RemoteDeleted);
        assert_eq!(classify(None, Some("b"), Some("a")), Change::RemoteNew);
        assert_eq!(classify(Some("b"), None, Some("a")), Change::LocalNew);
    }

    #[test]
    fn classify_flags_both_sides_changed_as_conflict() {
        assert_eq!(classify(Some("b"), Some("c"), Some("a")), Change::Conflict);
        assert_eq!(classify(Some("b"), Some("c"), None), Change::Conflict);
    }

    fn on_disk(files: &[(&str, &str)]) -> HashMap<String, (PathBuf, String)> {
        files
            .iter()
            .map(|(name, hash)| (name.to_string(), (PathBuf::from(name), hash.to_string())))
            .collect()
    }

    fn synced(count: usize) -> (HashMap<String, (String, String)>, HashMap<String, String>) {
        (0..count)
            .map(|n| (format!("{n}.md"), format!("hash {n}")))
            .map(|(name, hash)| {
                (
                    (name.clone(), (format!("/{name}"), hash.clone())),
                    (name, hash),
                )
            })
            .unzip()
    }

    #[test]
    fn an_empty_library_deletes_nothing_from_dropbox() {
        let (remote, base) = synced(1);
        let missing = Missing::find(&on_disk(&[]), &remote, &base);
        assert_eq!(missing.held, ["0.md"]);
        assert!(missing.deleted.is_empty());
    }

    #[test]
    fn a_library_begun_again_deletes_nothing_from_dropbox() {
        let (remote, base) = synced(3);
        let missing = Missing::find(&on_disk(&[("Welcome.md", "new")]), &remote, &base);
        assert_eq!(missing.held.len(), 3);
        assert!(missing.deleted.is_empty());
    }

    #[test]
    fn most_of_a_library_going_at_once_is_held() {
        let (remote, base) = synced(20);
        let left: Vec<_> = (0..9)
            .map(|n| (format!("{n}.md"), format!("hash {n}")))
            .collect();
        let left: Vec<_> = left.iter().map(|(n, h)| (n.as_str(), h.as_str())).collect();
        let missing = Missing::find(&on_disk(&left), &remote, &base);
        assert_eq!(missing.held.len(), 11);
        assert!(missing.deleted.is_empty());
    }

    #[test]
    fn a_few_deleted_writings_are_deleted_from_dropbox() {
        let (remote, base) = synced(3);
        let missing = Missing::find(&on_disk(&[("0.md", "hash 0")]), &remote, &base);
        assert_eq!(missing.deleted, ["1.md", "2.md"]);
        assert!(missing.held.is_empty());
    }

    #[test]
    fn a_renamed_binder_isnt_missing() {
        let (remote, base) = synced(2);
        let local = on_disk(&[("Book/0.md", "hash 0"), ("Book/1.md", "hash 1")]);
        let missing = Missing::find(&local, &remote, &base);
        assert_eq!(missing.deleted, ["0.md", "1.md"]);
        assert!(missing.held.is_empty());
    }

    #[test]
    fn api_arg_escapes_non_ascii() {
        let arg = serde_json::json!({ "path": "/Mémoire.md" });
        assert_eq!(ascii_escape_json(&arg), "{\"path\":\"/M\\u00e9moire.md\"}");
    }
}
