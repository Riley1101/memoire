//! Links in a block's text. A link isn't a node in
//! the engine but a `Link` on each text piece it covers, and formatting inside
//! a link splits it into several pieces; these find the whole of one.

use editor_core::{Block, Inline};

use super::*;

pub const DOC_REF_PREFIX: &str = "#writing/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkRange {
    pub start: usize,
    pub end: usize,
    pub href: String,
}

fn pieces(block: &Block) -> Vec<(usize, Option<&str>)> {
    let Some(content) = block.content() else {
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

pub fn label(href: &str) -> String {
    let Some(name) = href.strip_prefix(DOC_REF_PREFIX) else {
        return href.to_string();
    };
    let name = memoire_core::url::percent_decode(name);
    let base = memoire_core::name::base(&name);
    base.strip_suffix(".md")
        .or_else(|| base.strip_suffix(".MD"))
        .unwrap_or(base)
        .to_string()
}

impl EditorView {
    pub(super) fn edit_link_action(
        &mut self,
        _: &EditLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.edit_link(false, window, cx) {
            cx.propagate();
        }
    }

    pub(super) fn edit_link(
        &mut self,
        insert: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let selection = self.editor.selection();
        let (anchor, head) = (selection.anchor, selection.head);
        if anchor.block != head.block {
            return false;
        }
        let Some(block) = self.block(head.block) else {
            return false;
        };
        let (start, end, href, needs_text) = if anchor.offset != head.offset {
            let (start, end) = (
                anchor.offset.min(head.offset),
                anchor.offset.max(head.offset),
            );
            (start, end, href_within(block, start, end), false)
        } else if let Some(link) = link_at(block, head.offset) {
            (link.start, link.end, link.href, false)
        } else if insert {
            (head.offset, head.offset, String::new(), true)
        } else {
            return false;
        };
        let block = head.block;
        let field = |placeholder: &'static str, cx: &mut Context<Self>| {
            cx.new(|cx| TextField::new(placeholder, cx))
        };
        let href_field = field("Paste or type a link", cx);
        href_field.update(cx, |f, cx| f.set_text(&href, cx));
        let text_field = needs_text.then(|| field("Text", cx));
        let mut subscriptions = Vec::new();
        for f in text_field.iter().chain([&href_field]) {
            subscriptions.push(cx.subscribe_in(f, window, Self::link_field_event));
            subscriptions.push(cx.on_blur(&f.focus_handle(cx), window, |view, window, cx| {
                let inside = view.link.as_ref().is_some_and(|form| {
                    form.text
                        .iter()
                        .chain([&form.href])
                        .any(|f| f.focus_handle(cx).is_focused(window))
                });
                if !inside && view.link.take().is_some() {
                    cx.notify();
                }
            }));
        }
        let first = text_field.clone().unwrap_or_else(|| href_field.clone());
        self.link = Some(LinkForm {
            block,
            start,
            end,
            href: href_field,
            text: text_field,
            _subscriptions: subscriptions,
        });
        first.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    pub(super) fn link_field_event(
        &mut self,
        field: &Entity<TextField>,
        event: &FieldEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FieldEvent::Submit => self.apply_link(window, cx),
            FieldEvent::Cancel => {
                self.link = None;
                window.focus(&self.focus, cx);
                cx.notify();
            }
            FieldEvent::Next => {
                let Some(form) = &self.link else { return };
                let other = if field == &form.href {
                    form.text.clone()
                } else {
                    Some(form.href.clone())
                };
                if let Some(other) = other {
                    other.focus_handle(cx).focus(window, cx);
                }
            }
            _ => {}
        }
    }

    pub(super) fn apply_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.link.take() else { return };
        let url = normalize_href(form.href.read(cx).text());
        let (block, start, end) = (form.block, form.start, form.end);
        let commands = if let Some(text) = &form.text {
            let typed = text.read(cx).text().trim().to_string();
            let text = if typed.is_empty() { url.clone() } else { typed };
            if text.is_empty() {
                window.focus(&self.focus, cx);
                cx.notify();
                return;
            }
            let stop = start + text.chars().count();
            let mut commands = vec![select(block, start, start), EditorCommand::InsertText(text)];
            if !url.is_empty() {
                commands.push(select(block, start, stop));
                commands.push(EditorCommand::SetLink { url: Some(url) });
            }
            commands.push(select(block, stop, stop));
            commands
        } else {
            vec![
                select(block, start, end),
                EditorCommand::SetLink {
                    url: (!url.is_empty()).then_some(url),
                },
                select(block, end, end),
            ]
        };
        self.apply_all(commands, cx);
        window.focus(&self.focus, cx);
    }

    pub(super) fn remove_link(&mut self, link: LinkRange, cx: &mut Context<Self>) {
        let block = self.editor.selection().head.block;
        self.apply_all(
            vec![
                select(block, link.start, link.end),
                EditorCommand::SetLink { url: None },
                select(block, link.end, link.end),
            ],
            cx,
        );
    }

    pub(super) fn open_link(href: &str, cx: &mut Context<Self>) {
        if let Some(name) = href.strip_prefix(DOC_REF_PREFIX) {
            cx.emit(OpenWriting(memoire_core::url::percent_decode(name)));
        } else if is_web_or_mail(href) {
            cx.open_url(href);
        }
    }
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
