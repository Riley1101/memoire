//! "Open with": files the system hands the app, at launch or while it runs.
//!
//! macOS sends them to the running app itself, as `file://` addresses. Linux
//! and Windows start the app again with the files as arguments, so one copy
//! keeps a local socket (a file in the user's runtime folder; a named pipe on
//! Windows), and a copy started after it hands its files over and quits. Two
//! copies never edit one library.

use std::io::{Read, Write};
use std::path::PathBuf;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

/// The files the app was started with, absolute, since a copy already
/// running has another working folder.
pub fn launch_paths() -> Vec<PathBuf> {
    std::env::args_os()
        .skip(1)
        // Flags, such as the `-psn_…` old macOS adds.
        .filter(|arg| !arg.to_string_lossy().starts_with('-'))
        .map(PathBuf::from)
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
        .collect()
}

/// Files to open, from launch, the system or a later copy of the app; an
/// empty list asks only for the window to come forward.
pub struct Inbox {
    pub sender: UnboundedSender<Vec<PathBuf>>,
    pub receiver: UnboundedReceiver<Vec<PathBuf>>,
}

/// Becomes the copy that opens files, with `paths` the first to open; or,
/// when another copy already is, hands `paths` to it and returns `None`.
pub fn claim(paths: Vec<PathBuf>) -> Option<Inbox> {
    let (sender, receiver) = unbounded_channel();
    #[cfg(any(target_os = "linux", target_os = "freebsd", windows))]
    match socket::hand_over(&paths) {
        Ok(()) => return None,
        // Nobody listening: this copy is the one.
        Err(_) => socket::listen(sender.clone()),
    }
    if !paths.is_empty() {
        sender.send(paths).ok();
    }
    Some(Inbox { sender, receiver })
}

/// The paths in macOS's `file://` addresses; anything else is left out.
pub fn paths_from_urls(urls: &[String]) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|url| url.strip_prefix("file://"))
        // `file://localhost/…` is the same file.
        .map(|path| path.strip_prefix("localhost").unwrap_or(path))
        .map(|path| PathBuf::from(percent_decode(path)))
        .collect()
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1), bytes.get(i + 2)) {
            (b'%', Some(&h), Some(&l)) if hex(h).is_some() && hex(l).is_some() => {
                out.push((hex(h).unwrap() * 16 + hex(l).unwrap()) as u8);
                i += 3;
            }
            (b, _, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A message: its length, then the paths, each ended by a NUL.
fn encode(paths: &[PathBuf]) -> Vec<u8> {
    let mut body = Vec::new();
    for path in paths {
        body.extend_from_slice(path.to_string_lossy().as_bytes());
        body.push(0);
    }
    let mut message = (body.len() as u32).to_le_bytes().to_vec();
    message.extend(body);
    message
}

fn decode(reader: &mut impl Read) -> std::io::Result<Vec<PathBuf>> {
    let mut len = [0; 4];
    reader.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > 1 << 20 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut body = vec![0; len];
    reader.read_exact(&mut body)?;
    Ok(body
        .split(|b| *b == 0)
        .filter(|path| !path.is_empty())
        .map(|path| PathBuf::from(String::from_utf8_lossy(path).into_owned()))
        .collect())
}

/// The listening copy answers each message, so the sender knows it arrived
/// before quitting.
const RECEIVED: u8 = 1;

fn send(stream: &mut (impl Read + Write), paths: &[PathBuf]) -> std::io::Result<()> {
    stream.write_all(&encode(paths))?;
    stream.flush()?;
    let mut answer = [0];
    stream.read_exact(&mut answer)?;
    if answer[0] == RECEIVED {
        Ok(())
    } else {
        Err(std::io::ErrorKind::InvalidData.into())
    }
}

fn receive(stream: &mut (impl Read + Write)) -> std::io::Result<Vec<PathBuf>> {
    let paths = decode(stream)?;
    stream.write_all(&[RECEIVED])?;
    stream.flush()?;
    Ok(paths)
}

#[cfg(any(target_os = "linux", target_os = "freebsd", windows))]
mod socket {
    use std::path::PathBuf;

    use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
    use tokio::sync::mpsc::UnboundedSender;

    /// The user's own: their runtime folder is theirs alone, and a named
    /// pipe carries their name.
    fn name() -> std::io::Result<Name<'static>> {
        #[cfg(windows)]
        {
            use interprocess::local_socket::GenericNamespaced;
            let user = std::env::var("USERNAME").unwrap_or_default();
            format!("memoire-open-{user}").to_ns_name::<GenericNamespaced>()
        }
        #[cfg(not(windows))]
        {
            use interprocess::local_socket::GenericFilePath;
            let dir = dirs::runtime_dir().ok_or(std::io::ErrorKind::NotFound)?;
            dir.join("memoire-open.sock")
                .to_fs_name::<GenericFilePath>()
        }
    }

    pub fn hand_over(paths: &[PathBuf]) -> std::io::Result<()> {
        let mut stream = Stream::connect(name()?)?;
        super::send(&mut stream, paths)
    }

    /// Takes messages from later copies on a thread of its own. Without a
    /// socket (no runtime folder), each copy opens its own files.
    pub fn listen(sender: UnboundedSender<Vec<PathBuf>>) {
        let listener = match name().and_then(|name| {
            // A socket file left by a copy that crashed is nobody's now.
            ListenerOptions::new()
                .name(name)
                .try_overwrite(true)
                .create_sync()
        }) {
            Ok(listener) => listener,
            Err(error) => {
                eprintln!("memoire-gpui: can't listen for files to open: {error}");
                return;
            }
        };
        std::thread::Builder::new()
            .name("open-with".into())
            .spawn(move || {
                for mut stream in listener.incoming().filter_map(Result::ok) {
                    match super::receive(&mut stream) {
                        Ok(paths) => {
                            if sender.send(paths).is_err() {
                                return;
                            }
                        }
                        Err(error) => {
                            eprintln!("memoire-gpui: a file to open went astray: {error}")
                        }
                    }
                }
            })
            .ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_addresses_become_paths() {
        let urls = [
            "file:///Users/ann/My%20Novel.scriv".to_string(),
            "file://localhost/tmp/caf%C3%A9.md".to_string(),
            "https://example.com/x.md".to_string(),
        ];
        assert_eq!(
            paths_from_urls(&urls),
            vec![
                PathBuf::from("/Users/ann/My Novel.scriv"),
                PathBuf::from("/tmp/café.md"),
            ]
        );
    }

    /// One copy's paths reach the other whole, and it says so.
    #[cfg(unix)]
    #[test]
    fn paths_cross_between_copies() {
        let paths = vec![
            PathBuf::from("/a/Chapter one.docx"),
            PathBuf::from("/b/c.md"),
        ];
        let (mut theirs, mut ours) = std::os::unix::net::UnixStream::pair().unwrap();
        let listener = std::thread::spawn(move || receive(&mut theirs).unwrap());
        send(&mut ours, &paths).unwrap();
        assert_eq!(listener.join().unwrap(), paths);

        // An empty message only brings the window forward.
        let (mut theirs, mut ours) = std::os::unix::net::UnixStream::pair().unwrap();
        let listener = std::thread::spawn(move || receive(&mut theirs).unwrap());
        send(&mut ours, &[]).unwrap();
        assert!(listener.join().unwrap().is_empty());
    }
}
