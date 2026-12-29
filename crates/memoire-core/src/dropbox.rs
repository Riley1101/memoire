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
//! the pictures in binders' `Images` folders that writings show, and the data the
//! library keeps for itself (`library_data`).
//!
//! What to move, and which way, is `sync.rs`; this file signs in and talks to
//! Dropbox.

use crate::error::DropboxError;
use crate::secret::Secret;
use crate::url::{percent_decode, percent_encode};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write as IoWrite};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

mod sync;

pub use sync::Change;
use sync::clear_sync_state;

const DROPBOX_APP_KEY: &str = match option_env!("DROPBOX_APP_KEY") {
    Some(key) => key,
    None => "",
};

const REDIRECT_PORT: u16 = 53682;
const REDIRECT_URI: &str = "http://localhost:53682/";

const AUTH_TIMEOUT: Duration = Duration::from_secs(300);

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

async fn list(folder: &str) -> Result<HashMap<String, (String, String)>, DropboxError> {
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

struct Folder<'a>(&'a str);

impl sync::Remote for Folder<'_> {
    async fn list(&self) -> Result<HashMap<String, (String, String)>, DropboxError> {
        list(self.0).await
    }

    async fn upload(&self, relative: &str, contents: Vec<u8>) -> Result<(), DropboxError> {
        upload(&remote_path(self.0, relative), contents).await
    }

    async fn download(&self, path: &str) -> Result<Vec<u8>, DropboxError> {
        download(path).await
    }

    async fn delete(&self, path: &str) -> Result<(), DropboxError> {
        delete_remote(path).await
    }
}

pub async fn status(
    content_dir: &Path,
    folder: &str,
) -> Result<Vec<DropboxFileStatus>, DropboxError> {
    let base = sync::Base::load(&sync::state_path()?, content_dir, folder);
    sync::status(content_dir, &Folder(folder), base).await
}

pub async fn push(content_dir: &Path, folder: &str) -> Result<SyncResult, DropboxError> {
    let path = sync::state_path()?;
    let mut base = sync::Base::load(&path, content_dir, folder);
    let pushed = sync::push(content_dir, &Folder(folder), &mut base).await;
    base.save(&path)?;
    pushed
}

pub async fn pull(content_dir: &Path, folder: &str) -> Result<SyncResult, DropboxError> {
    let path = sync::state_path()?;
    let mut base = sync::Base::load(&path, content_dir, folder);
    let pulled = sync::pull(content_dir, &Folder(folder), &mut base).await;
    base.save(&path)?;
    pulled
}

#[cfg(test)]
mod dropbox_tests {
    use super::*;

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
    fn api_arg_escapes_non_ascii() {
        let arg = serde_json::json!({ "path": "/Mémoire.md" });
        assert_eq!(ascii_escape_json(&arg), "{\"path\":\"/M\\u00e9moire.md\"}");
    }
}
