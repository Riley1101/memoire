//! Scene metadata (`front-matter.js`): the synopsis, status and the rest kept
//! as YAML front matter at the top of a writing. Only the app's own keys are
//! read and written; anything else in the block is kept as it was, and an
//! unchanged block is written back byte for byte.

use gpui::Hsla;

use crate::theme::Colors;

/// The keys the app understands, in the order they are written.
const KEYS: [&str; 5] = ["synopsis", "status", "label", "order", "notes"];

/// Scrivener's default statuses, offered as presets. Any text is allowed.
pub const STATUS_PRESETS: [&str; 5] = [
    "To Do",
    "First Draft",
    "Revised Draft",
    "Final Draft",
    "Done",
];

/// The app's keys, by name; a missing key has no entry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta(Vec<(String, String)>);

impl Meta {
    pub fn get(&self, key: &str) -> &str {
        self.0
            .iter()
            .find(|(k, _)| k == key)
            .map_or("", |(_, v)| v.as_str())
    }

    /// Sets `key`; an empty value removes it.
    pub fn set(&mut self, key: &str, value: &str) {
        self.0.retain(|(k, _)| k != key);
        let value = value.trim();
        if !value.is_empty() {
            self.0.push((key.to_string(), value.to_string()));
        }
    }

    fn same(&self, other: &Meta) -> bool {
        KEYS.iter()
            .all(|k| self.get(k).trim() == other.get(k).trim())
    }
}

/// A writing's front matter, split into the app's keys and the rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrontMatter {
    pub meta: Meta,
    /// Lines the app doesn't own, kept verbatim.
    extra: Vec<String>,
    /// The block as it was read: `meta` as read, and the text.
    original: (Meta, String),
}

impl FrontMatter {
    /// Reads `raw`, a front matter block as `editor_core` splits it off (the
    /// fences and the blank line after included), or nothing.
    pub fn parse(raw: Option<&str>) -> Self {
        let Some(raw) = raw else {
            return Self::default();
        };
        let inner = raw
            .strip_prefix("---")
            .map(|r| r.trim_start_matches('\r').strip_prefix('\n').unwrap_or(r))
            .unwrap_or(raw);
        let inner = match inner.rfind("\n---") {
            Some(end) => &inner[..end],
            None => inner,
        };
        let lines: Vec<&str> = inner.lines().collect();
        let mut meta = Meta::default();
        let mut extra = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i];
            // An entry is its key line plus any indented lines that continue it.
            let mut end = i + 1;
            while end < lines.len()
                && (lines[end].starts_with(char::is_whitespace)
                    || (lines[end].is_empty()
                        && lines
                            .get(end + 1)
                            .is_some_and(|l| l.starts_with(char::is_whitespace))))
            {
                end += 1;
            }
            let continuation = &lines[i + 1..end];
            let entry = line
                .split_once(':')
                .filter(|(key, _)| is_key(key))
                .map(|(key, value)| (key, value.trim()));
            let ours = entry.filter(|(key, _)| KEYS.contains(key) && meta.get(key).is_empty());
            match ours {
                Some((key, value)) if is_block_scalar(value) => {
                    let indent = continuation
                        .iter()
                        .filter(|l| !l.trim().is_empty())
                        .map(|l| l.len() - l.trim_start().len())
                        .min()
                        .unwrap_or(0);
                    let body: Vec<&str> = continuation
                        .iter()
                        .map(|l| l.get(indent..).unwrap_or(""))
                        .collect();
                    let text = if value.starts_with('|') {
                        body.join("\n")
                    } else {
                        body.join(" ")
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                    };
                    meta.set(key, &text);
                }
                Some((key, value)) if !value.is_empty() => {
                    // Plain scalars may wrap onto indented lines, joined by spaces.
                    let folded = std::iter::once(value)
                        .chain(continuation.iter().map(|l| l.trim()))
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ");
                    meta.set(key, &scalar(&folded));
                }
                _ => {
                    extra.push(line.to_string());
                    extra.extend(continuation.iter().map(|l| l.to_string()));
                }
            }
            i = end;
        }
        Self {
            original: (meta.clone(), raw.to_string()),
            meta,
            extra,
        }
    }

    /// The block to write before the body: the original text when the app's
    /// keys haven't changed, else written afresh; nothing when it's empty.
    pub fn to_text(&self) -> String {
        if self.meta.same(&self.original.0) {
            return self.original.1.clone();
        }
        let mut lines = Vec::new();
        for key in KEYS {
            let value = self.meta.get(key).trim();
            if value.is_empty() {
                continue;
            }
            if key == "notes" {
                // Notes are JSON already; anything else wouldn't be valid YAML.
                if value.starts_with('[') && !value.contains('\n') {
                    lines.push(format!("notes: {value}"));
                }
                continue;
            }
            lines.push(format!("{key}: {}", json_string(value)));
        }
        let last = self.extra.len().saturating_sub(1);
        lines.extend(
            self.extra
                .iter()
                .enumerate()
                .filter(|(i, l)| !l.trim().is_empty() || *i < last)
                .map(|(_, l)| l.clone()),
        );
        if lines.is_empty() {
            return String::new();
        }
        format!("---\n{}\n---\n\n", lines.join("\n"))
    }

    /// After a save, what was written is what an unchanged block writes back.
    pub fn saved(&mut self) {
        self.original = (self.meta.clone(), self.to_text());
    }
}

fn is_key(key: &str) -> bool {
    let mut chars = key.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_block_scalar(value: &str) -> bool {
    let mut chars = value.chars();
    matches!(chars.next(), Some('|' | '>')) && matches!(chars.as_str(), "" | "+" | "-")
}

/// A YAML scalar: double-quoted as JSON, single-quoted with `''`, or plain.
fn scalar(value: &str) -> String {
    let value = value.trim();
    if value.starts_with('"') {
        return serde_json::from_str::<String>(value).unwrap_or_else(|_| {
            let inner = &value[1..];
            inner.strip_suffix('"').unwrap_or(inner).to_string()
        });
    }
    if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
        return value[1..value.len() - 1].replace("''", "'");
    }
    value.to_string()
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| format!("\"{value}\""))
}

/// `statusTone`: a status's dot colour, as the binder shows it.
pub fn status_colour(status: &str, c: &Colors) -> Hsla {
    match status.trim().to_lowercase().as_str() {
        "first draft" => c.warning.into(),
        "revised draft" => c.primary.into(),
        "final draft" | "done" => c.teal.into(),
        _ => Hsla::from(c.muted_foreground).opacity(0.4),
    }
}

/// A writing that links to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Backlink {
    pub name: String,
    pub title: String,
    pub folder: String,
}

/// `findBacklinks`: the writings among `files` (name, text) holding a link to
/// `target`, encoded as the editor writes it or typed raw; by title.
pub fn backlinks(target: &str, files: Vec<(String, String)>) -> Vec<Backlink> {
    let prefix = crate::editor::DOC_REF_PREFIX;
    let hrefs = [
        format!("]({prefix}{})", encode_uri_component(target)),
        format!("]({prefix}{target})"),
    ];
    let mut found: Vec<Backlink> = files
        .into_iter()
        .filter(|(name, text)| name != target && hrefs.iter().any(|h| text.contains(h)))
        .map(|(name, _)| {
            let (folder, file) = name.rsplit_once('/').unwrap_or(("", &name));
            Backlink {
                title: file.strip_suffix(".md").unwrap_or(file).to_string(),
                folder: folder.to_string(),
                name: name.clone(),
            }
        })
        .collect();
    found.sort_by_key(|a| a.title.to_lowercase());
    found
}

/// `encodeURIComponent`.
pub fn encode_uri_component(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &str = "---\nsynopsis: \"She finds \\\"the\\\" letter.\"\nstatus: First Draft\ntags: [a, b]\n---\n\n";

    #[test]
    fn reads_the_apps_keys_and_keeps_the_rest() {
        let fm = FrontMatter::parse(Some(RAW));
        assert_eq!(fm.meta.get("synopsis"), "She finds \"the\" letter.");
        assert_eq!(fm.meta.get("status"), "First Draft");
        assert_eq!(fm.meta.get("label"), "");
        // Untouched, the block goes back byte for byte.
        assert_eq!(fm.to_text(), RAW);
    }

    #[test]
    fn a_change_rewrites_the_apps_keys_and_keeps_the_rest() {
        let mut fm = FrontMatter::parse(Some(RAW));
        fm.meta.set("status", "Done");
        assert_eq!(
            fm.to_text(),
            "---\nsynopsis: \"She finds \\\"the\\\" letter.\"\nstatus: \"Done\"\ntags: [a, b]\n---\n\n"
        );
    }

    #[test]
    fn block_and_quoted_scalars() {
        let raw = "---\nsynopsis: |\n  Line one\n  line two\nstatus: 'It''s done'\n---\n";
        let fm = FrontMatter::parse(Some(raw));
        assert_eq!(fm.meta.get("synopsis"), "Line one\nline two");
        assert_eq!(fm.meta.get("status"), "It's done");
    }

    #[test]
    fn backlinks_find_encoded_and_raw_links() {
        let files = vec![
            (
                "A/One.md".into(),
                "See [x](#writing/Work%2FChapter%2011.md).".into(),
            ),
            (
                "Two.md".into(),
                "See [x](#writing/Work/Chapter 11.md).".into(),
            ),
            ("Three.md".into(), "No link.".into()),
            (
                "Work/Chapter 11.md".into(),
                "[me](#writing/Work%2FChapter%2011.md)".into(),
            ),
        ];
        let found = backlinks("Work/Chapter 11.md", files);
        let names: Vec<_> = found.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["A/One.md", "Two.md"]);
        assert_eq!(
            (found[0].title.as_str(), found[0].folder.as_str()),
            ("One", "A")
        );
    }

    #[test]
    fn no_front_matter_until_there_is_something_to_keep() {
        let mut fm = FrontMatter::parse(None);
        assert_eq!(fm.to_text(), "");
        fm.meta.set("status", "To Do");
        assert_eq!(fm.to_text(), "---\nstatus: \"To Do\"\n---\n\n");
        fm.meta.set("status", "");
        assert_eq!(fm.to_text(), "");
    }
}
