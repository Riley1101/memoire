//! Pictures in writings.
//!
//! An image a writer adds is copied into an `Images` folder in the writing's
//! binder (`Images` at the top level for a writing outside any binder), and
//! the writing links to it by a relative path, `![…](Images/harbour-3f2a1c.png)`
//! or `![…](../Images/…)` from a chapter folder. So the writing stays plain
//! Markdown any viewer shows, and a binder carries its pictures with it.
//!
//! Files are named by what they hold: the name they came with, made safe,
//! and the start of the bytes' SHA-256, so adding the same picture twice
//! keeps one file, and two different pictures never share a name.

use pulldown_cmark::{Event, Parser, Tag};
use sha2::{Digest, Sha256};
use std::io;
use std::path::{Path, PathBuf};

/// Name of the folder that holds a binder's pictures.
pub const IMAGES_DIR: &str = "Images";

/// The kinds of picture the editor shows.
pub const EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// True for a content-relative folder path that is, or is inside, an images
/// folder: the shared one (`Images`) or a binder's (`Novel/Images`).
pub fn is_images_folder(path: &str) -> bool {
    let dirs: Vec<&str> = path.split('/').collect();
    dirs.first() == Some(&IMAGES_DIR) || dirs.get(1) == Some(&IMAGES_DIR)
}

/// True for a content-relative file name that is a picture in an images
/// folder: what Dropbox sync carries besides writings.
pub fn is_image_name(name: &str) -> bool {
    let Some((dir, file)) = name.rsplit_once('/') else {
        return false;
    };
    let extension = file.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    is_images_folder(dir) && extension.is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
}

/// Every picture in an images folder under `root`: content-relative name
/// and path. What Dropbox sync carries besides writings.
pub fn list(root: &Path) -> io::Result<Vec<(String, PathBuf)>> {
    let mut folders = vec![IMAGES_DIR.to_string()];
    for entry in crate::disk::read_dir(root)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.file_type()?.is_dir() && !name.starts_with('.') && name != IMAGES_DIR {
            folders.push(format!("{name}/{IMAGES_DIR}"));
        }
    }
    let mut found = Vec::new();
    for folder in folders {
        let Ok(entries) = crate::disk::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in entries {
            let entry = entry?;
            let name = format!("{folder}/{}", entry.file_name().to_string_lossy());
            if entry.file_type()?.is_file() && is_image_name(&name) {
                found.push((name, entry.path()));
            }
        }
    }
    Ok(found)
}

/// The images folder a writing's pictures go in, content-relative.
pub fn images_dir_for(writing: &str) -> String {
    match binder_of(writing) {
        "" => IMAGES_DIR.to_string(),
        binder => format!("{binder}/{IMAGES_DIR}"),
    }
}

/// Copies `bytes` into the images folder of `writing` (content-relative)
/// under `root`, and returns the link the writing uses for it. `hint` is the
/// name it came with, if any. Fails for bytes that aren't a picture the
/// editor can show.
pub fn save(root: &Path, writing: &str, bytes: &[u8], hint: &str) -> io::Result<String> {
    let extension = sniff(bytes).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "That isn't a PNG, JPEG, GIF or WebP picture.",
        )
    })?;
    let digest = hex::encode(Sha256::digest(bytes));
    let name = format!("{}-{}.{extension}", slug(hint), &digest[..6]);
    let dir = images_dir_for(writing);
    let folder = root.join(&dir);
    crate::disk::create_dir_all(&folder)?;
    let path = folder.join(&name);
    if !crate::disk::exists(&path) {
        // Written aside and renamed, so a picture is never half there.
        let partial = folder.join(format!(".{name}.partial"));
        crate::disk::write(&partial, bytes)?;
        crate::disk::rename(&partial, &path)?;
    }
    Ok(link(dir_of(writing), &format!("{dir}/{name}")))
}

/// Removes the pictures nothing uses any more, and returns them
/// (content-relative name, path).
///
/// Only pictures the app saved (`save` names them `slug-123abc.ext`) are
/// considered, so a file put in an images folder by hand is never touched,
/// nor one saved in the last day (its writing may not be saved yet). One is
/// in use while any writing links to it: in the library, in the trash
/// (which can be restored), or in any version in the history at `history`.
/// Matched by file name, which the hash makes unique.
pub fn remove_unused(root: &Path, history: Option<&Path>) -> io::Result<Vec<(String, PathBuf)>> {
    let day_ago = web_time::SystemTime::now() - web_time::Duration::from_secs(24 * 60 * 60);
    let mut unused: Vec<(String, PathBuf)> = list(root)?
        .into_iter()
        .filter(|(_, path)| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_saved_name)
        })
        .filter(|(_, path)| {
            crate::disk::metadata(path)
                .and_then(|m| m.modified())
                .is_ok_and(|modified| modified < day_ago)
        })
        .collect();
    // Drops from `unused` each picture `text` links to.
    fn keep_used(unused: &mut Vec<(String, PathBuf)>, text: &str) {
        let decoded = text.contains('%').then(|| percent_decode(text));
        unused.retain(|(_, path)| {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            !text.contains(name) && !decoded.as_deref().is_some_and(|d| d.contains(name))
        });
    }
    let mut writings = Vec::new();
    markdown_files(root, &mut writings);
    for path in writings {
        if let Ok(text) = crate::disk::read_to_string(&path) {
            keep_used(&mut unused, &text);
        }
    }
    if let Some(history) = history.filter(|_| !unused.is_empty()) {
        let mut tree = crate::undotree::UndoTree::load(history)?;
        for name in tree.names() {
            let Some(versions) = tree.get_history(&name) else {
                continue;
            };
            for index in 0..versions.nodes.len() {
                if let Some(text) = versions.content_of(crate::undotree::NodeIndex(index)) {
                    keep_used(&mut unused, &text);
                }
            }
        }
    }
    for (_, path) in &unused {
        crate::disk::remove_file(path)?;
    }
    Ok(unused)
}

/// A name `save` gives: a slug, a dash, six hex digits, a picture extension.
fn is_saved_name(name: &str) -> bool {
    let Some((stem, extension)) = name.rsplit_once('.') else {
        return false;
    };
    let hash = stem.rsplit_once('-').map_or("", |(_, hash)| hash);
    EXTENSIONS.contains(&extension)
        && hash.len() == 6
        && hash.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// Every Markdown file under `dir`, the trash's included; other hidden
/// folders (`.git`) are skipped.
fn markdown_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = crate::disk::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if crate::disk::is_dir(&path) {
            if !name.starts_with('.') || name == crate::trash::TRASH_DIR {
                markdown_files(&path, out);
            }
        } else if name.ends_with(".md") {
            out.push(path);
        }
    }
}

/// The largest picture fetched from the web, in bytes.
#[cfg(feature = "desktop")]
const MAX_DOWNLOAD: usize = 25 * 1024 * 1024;

/// The address of a picture on the web (`http` or `https`), if `source` is one.
pub fn web_address(source: &str) -> Option<&str> {
    let source = source.trim();
    let (scheme, rest) = source.split_once("://")?;
    let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    (web && !rest.is_empty()).then_some(source)
}

/// Fetches a picture from the web: its bytes and their extension. Fails for
/// anything that isn't a PNG, JPEG, GIF or WebP, or is over 25 MB. Needs a
/// tokio runtime.
#[cfg(feature = "desktop")]
pub async fn download(address: &str) -> Result<(Vec<u8>, &'static str), String> {
    // Some hosts (Wikimedia among them) turn away a request that names no
    // client.
    let client = reqwest::Client::builder()
        .user_agent(concat!("Memoire/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .map_err(|error| error.to_string())?;
    let mut response = client
        .get(address)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.without_url().to_string())?;
    let too_big = || format!("It's over {} MB.", MAX_DOWNLOAD / 1024 / 1024);
    if response
        .content_length()
        .is_some_and(|length| length > MAX_DOWNLOAD as u64)
    {
        return Err(too_big());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| error.without_url().to_string())?
    {
        if bytes.len() + chunk.len() > MAX_DOWNLOAD {
            return Err(too_big());
        }
        bytes.extend_from_slice(&chunk);
    }
    let extension =
        sniff(&bytes).ok_or_else(|| "It isn't a PNG, JPEG, GIF or WebP picture.".to_string())?;
    Ok((bytes, extension))
}

/// The file a writing's image source points at, for a writing in
/// `writing_dir`. `None` for a picture on the web or embedded in the text.
pub fn resolve(writing_dir: &Path, source: &str) -> Option<PathBuf> {
    let source = source.trim();
    if source.is_empty() || source.starts_with('#') || has_scheme(source) {
        let path = source.strip_prefix("file://")?;
        return Some(PathBuf::from(percent_decode(path)));
    }
    let path = PathBuf::from(percent_decode(source));
    let path = if path.is_absolute() {
        path
    } else {
        writing_dir.join(path)
    };
    // `Chapter/../Images/x.png` as `Images/x.png`, worked out on the path
    // alone (the folders needn't exist).
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir if clean.file_name().is_some() => {
                clean.pop();
            }
            part => clean.push(part),
        }
    }
    Some(clean)
}

/// Rewrites a moved writing's image links so they still find their files.
///
/// `old_name` and `new_name` are the writing's content-relative names before
/// and after; `moved` is what was moved (the writing itself, or a folder it
/// is in) and where to. A picture from another binder's images folder is
/// copied into the new binder's, so the binder carries it. `None` when no
/// link needed changing.
pub fn relink(
    root: &Path,
    old_name: &str,
    new_name: &str,
    moved: (&str, &str),
    markdown: &str,
) -> Option<String> {
    let follow = |path: String| -> String {
        let (from, to) = moved;
        match path.strip_prefix(from) {
            Some("") => to.to_string(),
            Some(rest) if rest.starts_with('/') => format!("{to}{rest}"),
            _ => path,
        }
    };
    rewrite_images(markdown, |dest| {
        if dest.is_empty() || dest.starts_with('#') || has_scheme(dest) || dest.starts_with('/') {
            return None;
        }
        let mut target = follow(normalize(dir_of(old_name), &percent_decode(dest))?);
        let elsewhere = target
            .rsplit_once('/')
            .filter(|(dir, _)| is_images_folder(dir) && binder_of(&target) != binder_of(new_name))
            .map(|(_, file)| file.to_string());
        if let Some(file) = elsewhere {
            let home = format!("{}/{file}", images_dir_for(new_name));
            let copied = crate::disk::exists(root.join(&home))
                || crate::disk::create_dir_all(root.join(images_dir_for(new_name)))
                    .and_then(|()| crate::disk::copy(root.join(&target), root.join(&home)))
                    .is_ok();
            if copied {
                target = home;
            }
        }
        Some(link(dir_of(new_name), &target))
    })
}

/// A writing's image links made absolute, for a writing in `writing_dir`:
/// what an export works from once writings from different folders are
/// joined into one. Links to files that aren't there are left alone.
pub fn absolutize(writing_dir: &Path, markdown: &str) -> String {
    let fresh = rewrite_images(markdown, |dest| {
        let file = resolve(writing_dir, dest).filter(|file| crate::disk::is_file(file))?;
        // Forward slashes: a backslash would escape the next character.
        let file = file.to_string_lossy().replace('\\', "/");
        Some(if file.contains([' ', '(', ')']) {
            format!("<{file}>")
        } else {
            file
        })
    });
    fresh.unwrap_or_else(|| markdown.to_string())
}

/// Replaces each image's destination with what `fresh` gives for it (as it
/// would be written in Markdown, `<…>` around one with spaces), keeping the
/// rest of the text as it is. `None` when nothing changed.
fn rewrite_images(markdown: &str, mut fresh: impl FnMut(&str) -> Option<String>) -> Option<String> {
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (event, range) in Parser::new(markdown).into_offset_iter() {
        let Event::Start(Tag::Image { dest_url, .. }) = event else {
            continue;
        };
        let dest = dest_url.to_string();
        let Some(fresh) = fresh(&dest).filter(|fresh| *fresh != dest) else {
            continue;
        };
        // The destination as written, inside the image's `(…)`.
        let source = &markdown[range.clone()];
        let Some(open) = source.rfind("](") else {
            continue;
        };
        let start = range.start + open + 2;
        let rest = &markdown[start..range.end];
        let skip = rest.len() - rest.trim_start().len();
        let (start, rest) = (start + skip, rest.trim_start());
        let (start, rest) = match rest.strip_prefix('<') {
            Some(inner) => (start + 1, inner),
            None => (start, rest),
        };
        if rest.starts_with(&dest) {
            let end = start + dest.len();
            let bracketed = markdown[..start].ends_with('<');
            let written = if bracketed {
                fresh
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .to_string()
            } else {
                fresh
            };
            edits.push((start..end, written));
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut out = markdown.to_string();
    for (range, text) in edits.into_iter().rev() {
        out.replace_range(range, &text);
    }
    Some(out)
}

/// The link from a writing in `from_dir` to `target`, both content-relative.
fn link(from_dir: &str, target: &str) -> String {
    let from: Vec<&str> = from_dir.split('/').filter(|s| !s.is_empty()).collect();
    let to: Vec<&str> = target.split('/').filter(|s| !s.is_empty()).collect();
    let shared = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - shared];
    parts.extend(&to[shared..]);
    let path = parts.join("/");
    // A space or a bracket would end a bare destination early.
    if path.contains([' ', '(', ')']) {
        format!("<{path}>")
    } else {
        path
    }
}

/// `dir` joined with the relative `path`, `.` and `..` worked out; `None`
/// when it climbs out of the content folder.
fn normalize(dir: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = dir.split('/').filter(|s| !s.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

/// The folder a content-relative name is in, `""` at the top.
fn dir_of(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// The binder a content-relative name is in, `""` at the top.
fn binder_of(name: &str) -> &str {
    name.split_once('/').map_or("", |(binder, _)| binder)
}

fn has_scheme(source: &str) -> bool {
    source.split_once(':').is_some_and(|(scheme, _)| {
        scheme.len() > 1
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    })
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let escaped = (bytes[i] == b'%')
            .then(|| value.get(i + 1..i + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        if let Some(byte) = escaped {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The extension for a picture's bytes, by their signature.
fn sniff(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// A file name made safe and short: lower case letters, digits and dashes.
fn slug(hint: &str) -> String {
    let stem = Path::new(hint)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let mut out = String::new();
    for c in stem.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.chars().count() >= 40 {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "image".to_string()
    } else {
        out.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    #[test]
    fn only_http_and_https_are_web_addresses() {
        assert_eq!(
            web_address(" https://x.org/a.png "),
            Some("https://x.org/a.png")
        );
        assert_eq!(
            web_address("HTTP://x.org/a.png"),
            Some("HTTP://x.org/a.png")
        );
        assert_eq!(web_address("https://"), None);
        assert_eq!(web_address("file:///tmp/a.png"), None);
        assert_eq!(web_address("data:image/png;base64,AA"), None);
        assert_eq!(web_address("Images/a.png"), None);
    }

    #[test]
    fn only_saved_pictures_nothing_uses_are_removed() {
        let root = tempfile::tempdir().unwrap();
        let history = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name);
        let picture = |name: &str, days_old: u64| {
            let path = at(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, PNG).unwrap();
            let when = std::time::SystemTime::now()
                - std::time::Duration::from_secs(days_old * 24 * 60 * 60);
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(when)
                .unwrap();
        };
        picture("Novel/Images/used-aaaaaa.png", 3);
        picture("Novel/Images/gone-bbbbbb.png", 3);
        picture("Novel/Images/history-cccccc.png", 3);
        picture("Novel/Images/trashed-dddddd.png", 3);
        picture("Novel/Images/fresh-eeeeee.png", 0);
        picture("Novel/Images/mine.png", 3);
        picture("Images/top-ffffff.png", 3);
        std::fs::write(at("Novel/A.md"), "![](Images/used-aaaaaa.png)").unwrap();
        std::fs::create_dir_all(at(".trash/1/payload")).unwrap();
        std::fs::write(
            at(".trash/1/payload/B.md"),
            "![](../Images/trashed-dddddd.png)",
        )
        .unwrap();
        let mut tree = crate::undotree::UndoTree::load(history.path()).unwrap();
        tree.add_change("Novel/A.md", "![](Images/history-cccccc.png)");
        tree.add_change("Novel/A.md", "![](Images/used-aaaaaa.png)");
        tree.save().unwrap();

        let mut removed: Vec<String> = remove_unused(root.path(), Some(history.path()))
            .unwrap()
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        removed.sort();
        assert_eq!(
            removed,
            ["Images/top-ffffff.png", "Novel/Images/gone-bbbbbb.png"]
        );
        assert!(!at("Novel/Images/gone-bbbbbb.png").exists());
        for kept in [
            "used-aaaaaa",
            "history-cccccc",
            "trashed-dddddd",
            "fresh-eeeeee",
        ] {
            assert!(at(&format!("Novel/Images/{kept}.png")).exists(), "{kept}");
        }
        assert!(at("Novel/Images/mine.png").exists());
    }

    #[test]
    fn a_picture_goes_in_its_binders_images_folder() {
        let dir = tempfile_dir();
        let root = dir.path();
        let link = save(root, "Novel/Part 1/Scene.md", PNG, "My Harbour (dawn).png").unwrap();
        assert!(link.starts_with("../Images/my-harbour-dawn-"), "{link}");
        assert!(link.ends_with(".png"));
        let file = root.join("Novel").join(link.trim_start_matches("../"));
        assert_eq!(std::fs::read(&file).unwrap(), PNG);

        // The same bytes again: the same file, nothing new.
        let again = save(root, "Novel/Other.md", PNG, "My Harbour (dawn).png").unwrap();
        assert_eq!(again, link.trim_start_matches("../"));
        assert_eq!(
            std::fs::read_dir(root.join("Novel/Images"))
                .unwrap()
                .count(),
            1
        );

        let loose = save(root, "Note.md", PNG, "").unwrap();
        assert!(loose.starts_with("Images/image-"), "{loose}");
        assert!(save(root, "Note.md", b"not a picture", "x").is_err());
    }

    #[test]
    fn sources_resolve_against_the_writing() {
        let dir = Path::new("/c/Novel/Part 1");
        assert_eq!(
            resolve(dir, "../Images/a%20b.png"),
            Some(PathBuf::from("/c/Novel/Images/a b.png"))
        );
        assert_eq!(
            resolve(dir, "/abs/x.png"),
            Some(PathBuf::from("/abs/x.png"))
        );
        assert_eq!(
            resolve(dir, "file:///abs/x.png"),
            Some(PathBuf::from("/abs/x.png"))
        );
        assert_eq!(resolve(dir, "https://example.com/x.png"), None);
        assert_eq!(resolve(dir, "data:image/png;base64,AAAA"), None);
    }

    #[test]
    fn a_moved_writing_still_finds_its_pictures() {
        let dir = tempfile_dir();
        let root = dir.path();
        std::fs::create_dir_all(root.join("Novel/Images")).unwrap();
        std::fs::write(root.join("Novel/Images/a.png"), PNG).unwrap();
        let text = "Hi ![a](../Images/a.png \"t\") and ![w](https://x.org/w.png)\n";

        // Deeper in the same binder: only the path changes.
        let moved = relink(
            root,
            "Novel/Part 1/Scene.md",
            "Novel/Part 1/Ch/Scene.md",
            ("Novel/Part 1/Scene.md", "Novel/Part 1/Ch/Scene.md"),
            text,
        )
        .unwrap();
        assert_eq!(
            moved,
            "Hi ![a](../../Images/a.png \"t\") and ![w](https://x.org/w.png)\n"
        );

        // Into another binder: the picture is copied there.
        let moved = relink(
            root,
            "Novel/Part 1/Scene.md",
            "Other Book/Scene.md",
            ("Novel/Part 1/Scene.md", "Other Book/Scene.md"),
            text,
        )
        .unwrap();
        assert!(moved.starts_with("Hi ![a](Images/a.png \"t\")"), "{moved}");
        assert!(root.join("Other Book/Images/a.png").exists());

        // A folder renamed around it: nothing to change.
        assert_eq!(
            relink(
                root,
                "Novel/Part 1/Scene.md",
                "Novel/One/Scene.md",
                ("Novel/Part 1", "Novel/One"),
                text
            ),
            None
        );
    }

    #[test]
    fn links_with_spaces_are_bracketed() {
        assert_eq!(link("A/B", "A/My pics/x.png"), "<../My pics/x.png>");
        assert_eq!(link("", "Images/x.png"), "Images/x.png");
    }

    #[test]
    fn only_pictures_in_images_folders_are_image_names() {
        assert!(is_image_name("Novel/Images/a.PNG"));
        assert!(is_image_name("Images/a.webp"));
        assert!(!is_image_name("Novel/Ch/Images/a.png"));
        assert!(!is_image_name("Novel/Images/notes.md"));
        assert!(!is_image_name("a.png"));
    }

    #[test]
    fn listing_finds_pictures_in_every_images_folder() {
        let dir = tempfile_dir();
        let root = dir.path();
        save(root, "Novel/Scene.md", PNG, "a").unwrap();
        save(root, "Note.md", PNG, "b").unwrap();
        std::fs::write(root.join("Novel/Images/.x.png.partial"), PNG).unwrap();
        std::fs::write(root.join("Novel/Images/notes.txt"), "x").unwrap();
        let mut names: Vec<String> = list(root).unwrap().into_iter().map(|(n, _)| n).collect();
        names.sort();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[0].starts_with("Images/b-"));
        assert!(names[1].starts_with("Novel/Images/a-"));
    }

    fn tempfile_dir() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }
}
