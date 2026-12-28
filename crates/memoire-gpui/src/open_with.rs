//! "Open with": files the system hands the app, at launch or while it runs.
//!
//! macOS sends them to the running app itself, as `file://` addresses. Linux
//! and Windows start the app again with the files as arguments, so one copy
//! keeps a local socket (a file in the user's runtime folder; a named pipe on
//! Windows), and a copy started after it hands its files over and quits. Two
//! copies never edit one library.

use std::path::PathBuf;

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub fn launch_paths() -> Vec<PathBuf> {
    std::env::args_os()
        .skip(1)
        .filter(|arg| !arg.to_string_lossy().starts_with('-'))
        .map(PathBuf::from)
        .map(|p| std::fs::canonicalize(&p).unwrap_or(p))
        .collect()
}

pub struct Inbox {
    pub sender: UnboundedSender<Vec<PathBuf>>,
    pub receiver: UnboundedReceiver<Vec<PathBuf>>,
}

pub fn claim(paths: Vec<PathBuf>) -> Option<Inbox> {
    let (sender, receiver) = unbounded_channel();
    #[cfg(any(target_os = "linux", target_os = "freebsd", windows))]
    match socket::hand_over(&paths) {
        Ok(()) => return None,
        Err(_) => socket::listen(sender.clone()),
    }
    if !paths.is_empty() {
        sender.send(paths).ok();
    }
    Some(Inbox { sender, receiver })
}

pub fn paths_from_urls(urls: &[String]) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|url| url.strip_prefix("file://"))
        .map(|path| path.strip_prefix("localhost").unwrap_or(path))
        .map(|path| PathBuf::from(memoire_core::url::percent_decode(path)))
        .collect()
}

#[cfg(any(test, target_os = "linux", target_os = "freebsd", windows))]
mod wire {
    use std::io::{Read, Write};
    use std::path::PathBuf;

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

    const RECEIVED: u8 = 1;

    pub fn send(stream: &mut (impl Read + Write), paths: &[PathBuf]) -> std::io::Result<()> {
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

    pub fn receive(stream: &mut (impl Read + Write)) -> std::io::Result<Vec<PathBuf>> {
        let paths = decode(stream)?;
        stream.write_all(&[RECEIVED])?;
        stream.flush()?;
        Ok(paths)
    }
}

#[cfg(any(target_os = "linux", target_os = "freebsd", windows))]
mod socket {
    use std::path::PathBuf;

    use interprocess::local_socket::{ListenerOptions, Name, Stream, prelude::*};
    use tokio::sync::mpsc::UnboundedSender;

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
        super::wire::send(&mut stream, paths)
    }

    pub fn listen(sender: UnboundedSender<Vec<PathBuf>>) {
        let listener = match name().and_then(|name| {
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
                    match super::wire::receive(&mut stream) {
                        Ok(paths) => {
                            if sender.send(paths).is_err() {
                                return;
                            }
                        }
                        Err(error) => {
                            eprintln!("memoire-gpui: a file to open went astray: {error}");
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

    #[cfg(unix)]
    #[test]
    fn paths_cross_between_copies() {
        use super::wire::{receive, send};

        let paths = vec![
            PathBuf::from("/a/Chapter one.docx"),
            PathBuf::from("/b/c.md"),
        ];
        let (mut theirs, mut ours) = std::os::unix::net::UnixStream::pair().unwrap();
        let listener = std::thread::spawn(move || receive(&mut theirs).unwrap());
        send(&mut ours, &paths).unwrap();
        assert_eq!(listener.join().unwrap(), paths);

        let (mut theirs, mut ours) = std::os::unix::net::UnixStream::pair().unwrap();
        let listener = std::thread::spawn(move || receive(&mut theirs).unwrap());
        send(&mut ours, &[]).unwrap();
        assert!(listener.join().unwrap().is_empty());
    }
}
