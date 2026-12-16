//! Links in a block's text: `$lib/editor/links.js`. A link isn't a node in
//! the engine but a `Link` on each text piece it covers, and formatting inside
//! a link splits it into several pieces; these find the whole of one.

use editor_core::{Block, BlockKind, Inline};

/// The prefix of a link to another writing (`doc-ref.js`).
pub const DOC_REF_PREFIX: &str = "#writing/";

/// A link's extent in engine offsets, and where it goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRange {
    pub start: usize,
    pub end: usize,
    pub href: String,
}

/// Each text piece's char length and href (`None` for an atom or plain text).
fn pieces(block: &Block) -> Vec<(usize, Option<&str>)> {
    let (BlockKind::Paragraph { content } | BlockKind::Heading { content, .. }) = &block.kind
    else {
        return Vec::new();
    };
    content
        .pieces()
        .iter()
        .map(|piece| match piece {
            Inline::Text { text, link, .. } => {
                (text.chars().count(), link.as_ref().map(|l| l.url.as_str()))
            }
            _ => (1, None),
        })
        .collect()
}

/// The link the caret at `offset` touches, either edge included, so a caret
/// just after a link still shows it.
pub fn link_at(block: &Block, offset: usize) -> Option<LinkRange> {
    let mut at = 0;
    let mut open: Option<LinkRange> = None;
    for (len, href) in pieces(block) {
        if let Some(link) = &open
            && href != Some(link.href.as_str())
        {
            if link.start <= offset && offset <= link.end {
                return open;
            }
            open = None;
        }
        if let Some(href) = href {
            let link = open.get_or_insert_with(|| LinkRange {
                start: at,
                end: at,
                href: href.to_string(),
            });
            link.end = at + len;
        }
        at += len;
    }
    open.filter(|link| link.start <= offset && offset <= link.end)
}

/// The first href inside `start..end`, or empty.
pub fn href_within(block: &Block, start: usize, end: usize) -> String {
    let mut at = 0;
    for (len, href) in pieces(block) {
        let next = at + len;
        if let Some(href) = href
            && next > start
            && at < end
        {
            return href.to_string();
        }
        at = next;
    }
    String::new()
}

/// What the writer typed, as an href: a bare domain gets `https://`, a bare
/// address `mailto:`; anything with a scheme or a path is kept.
/// Whether `href` is a web or mail address, the only kinds handed to the
/// system to open.
pub fn is_web_or_mail(href: &str) -> bool {
    href.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "mailto"]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s))
    })
}

pub fn normalize_href(raw: &str) -> String {
    let href = raw.trim();
    let has_scheme = href.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    if href.is_empty() || has_scheme || href.starts_with(['#', '/', '.']) {
        return href.to_string();
    }
    if !href.contains(char::is_whitespace)
        && !href.contains('/')
        && let Some((user, domain)) = href.split_once('@')
        && !user.is_empty()
        && !domain.contains('@')
        && domain
            .split_once('.')
            .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())
    {
        return format!("mailto:{href}");
    }
    let host = href.split(['/', '?', '#', ':']).next().unwrap_or("");
    let tld = host.rsplit_once('.').map(|(_, tld)| tld);
    if !host.contains(char::is_whitespace)
        && !host.contains('@')
        && tld.is_some_and(|t| t.len() >= 2 && t.chars().all(|c| c.is_ascii_alphabetic()))
    {
        return format!("https://{href}");
    }
    href.to_string()
}

/// What a link shows as: a writing's title for a link to one, else the URL.
pub fn label(href: &str) -> String {
    let Some(name) = href.strip_prefix(DOC_REF_PREFIX) else {
        return href.to_string();
    };
    let name = percent_decode(name);
    let base = name.rsplit('/').next().unwrap_or(&name);
    base.strip_suffix(".md")
        .or_else(|| base.strip_suffix(".MD"))
        .unwrap_or(base)
        .to_string()
}

/// `decodeURIComponent`, leaving a malformed escape as it is.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(hex) = text.get(i + 1..i + 3)
            && let Ok(byte) = u8::from_str_radix(hex, 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_mail_addresses_open() {
        assert!(is_web_or_mail("https://example.com"));
        assert!(is_web_or_mail("HTTP://example.com"));
        assert!(is_web_or_mail("mailto:a@b.co"));
        assert!(!is_web_or_mail("file:///usr/bin/thing"));
        assert!(!is_web_or_mail("javascript:alert(1)"));
        assert!(!is_web_or_mail("notes.md"));
        assert!(!is_web_or_mail(""));
    }

    fn block(md: &str) -> Block {
        editor_core::markdown::parse("test", md).blocks()[0].clone()
    }

    #[test]
    fn finds_the_whole_link_even_split_by_formatting() {
        let b = block("see [the **bold** site](https://x.org) now");
        let link = LinkRange {
            start: 4,
            end: 17,
            href: "https://x.org".into(),
        };
        assert_eq!(link_at(&b, 4), Some(link.clone()));
        assert_eq!(link_at(&b, 10), Some(link.clone()));
        assert_eq!(link_at(&b, 17), Some(link));
        assert_eq!(link_at(&b, 2), None);
        assert_eq!(link_at(&b, 19), None);
        assert_eq!(href_within(&b, 0, 6), "https://x.org");
        assert_eq!(href_within(&b, 0, 4), "");
    }

    #[test]
    fn typed_addresses_become_hrefs() {
        assert_eq!(normalize_href(" example.com "), "https://example.com");
        assert_eq!(normalize_href("example.com/a?b"), "https://example.com/a?b");
        assert_eq!(normalize_href("me@example.com"), "mailto:me@example.com");
        assert_eq!(normalize_href("https://x.org"), "https://x.org");
        assert_eq!(normalize_href("#writing/a.md"), "#writing/a.md");
        assert_eq!(normalize_href("just words"), "just words");
        assert_eq!(normalize_href(""), "");
    }

    #[test]
    fn a_link_to_a_writing_shows_its_title() {
        assert_eq!(label("#writing/Work%2FChapter%2011.md"), "Chapter 11");
        assert_eq!(label("https://x.org"), "https://x.org");
    }
}
