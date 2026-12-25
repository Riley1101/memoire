//! Finding the YAML front matter block at the top of a file.
//!
//! A Markdown document may also open with a thematic break (`---`), so a
//! block only counts as front matter when it reads like YAML. Everything that
//! needs to tell a writing's metadata from its text asks here, so a file is
//! classified the same way wherever it is read.

/// A text that opens with a front matter block, in its parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Split<'a> {
    pub block: &'a str,
    pub inner: &'a str,
    pub body: &'a str,
}

pub fn split(text: &str) -> Option<Split<'_>> {
    let after_open = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))?;
    let open_len = text.len() - after_open.len();

    let mut inner_len = 0;
    let close_len = after_open.split_inclusive('\n').find_map(|line| {
        if line.trim_end() == "---" {
            Some(line.len())
        } else {
            inner_len += line.len();
            None
        }
    })?;

    let inner = &after_open[..inner_len];
    if !looks_like_yaml(inner) {
        return None;
    }
    let block_len = open_len + inner_len + close_len;
    Some(Split {
        block: &text[..block_len],
        inner,
        body: &text[block_len..],
    })
}

pub fn body(text: &str) -> &str {
    split(text).map_or(text, |split| split.body)
}

fn looks_like_yaml(inner: &str) -> bool {
    let mut lines = inner.lines();
    if !lines.next().is_some_and(|first| key_of(first).is_some()) {
        return false;
    }
    lines.all(|line| {
        line.is_empty()
            || key_of(line).is_some()
            || line.starts_with(char::is_whitespace)
            || line.starts_with("- ")
            || line.starts_with('#')
    })
}

pub(crate) fn key_of(line: &str) -> Option<(&str, &str)> {
    let (key, value) = line.split_once(':')?;
    let mut chars = key.chars();
    let first = chars.next()?;
    let ok = (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    ok.then(|| (key, value.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yaml_block_is_split_from_its_body() {
        let split = split("---\nstatus: Done\ntags:\n  - a\n---\n\nBody").unwrap();
        assert_eq!(split.block, "---\nstatus: Done\ntags:\n  - a\n---\n");
        assert_eq!(split.inner, "status: Done\ntags:\n  - a\n");
        assert_eq!(split.body, "\nBody");
    }

    #[test]
    fn windows_line_endings_are_understood() {
        let split = split("---\r\nstatus: Done\r\n---\r\nBody").unwrap();
        assert_eq!(split.inner, "status: Done\r\n");
        assert_eq!(split.body, "Body");
    }

    #[test]
    fn a_thematic_break_is_not_front_matter() {
        for text in [
            "Plain",
            "---\n\nNot metadata\n---\n",
            "---\nSome prose here.\n---\n",
            "---\nstatus: never closed\n",
            "---\n---\n",
        ] {
            assert_eq!(split(text), None, "{text:?}");
            assert_eq!(body(text), text);
        }
    }
}
