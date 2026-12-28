//! The manuscript as one Markdown file.

use super::*;

pub(super) fn compile_markdown(request: &ExportRequest, parts: &[Part]) -> String {
    let mut out = String::new();
    if !request.title.trim().is_empty() {
        out.push_str(&format!(
            "# {}\n\n",
            escape_inline_markdown(request.title.trim())
        ));
        if !request.author.trim().is_empty() {
            out.push_str(&format!(
                "*{}*\n\n",
                escape_inline_markdown(request.author.trim())
            ));
        }
    }
    let shift = if request.title.trim().is_empty() {
        0
    } else {
        1
    };
    let mut current_level = shift;
    let mut previous_was_document = false;
    let mut script = String::new();

    for part in parts {
        match part {
            Part::Heading { level, text } => {
                flush_script(&mut script, &mut out);
                let level = (*level as usize + shift).min(6);
                out.push_str(&format!(
                    "{} {}\n\n",
                    "#".repeat(level),
                    escape_inline_markdown(text)
                ));
                current_level = level;
                previous_was_document = false;
            }
            Part::Document {
                title,
                markdown,
                screenplay,
                ..
            } => {
                let title = title.as_deref().filter(|t| !t.trim().is_empty());
                let separated = previous_was_document && !request.scene_separator.trim().is_empty();
                if separated || title.is_some() || !screenplay {
                    flush_script(&mut script, &mut out);
                }
                if separated {
                    out.push_str(&format!(
                        "{}\n\n",
                        escape_separator(&request.scene_separator)
                    ));
                }
                let mut inner_level = current_level;
                if let Some(title) = title {
                    inner_level = (current_level + 1).min(6);
                    out.push_str(&format!(
                        "{} {}\n\n",
                        "#".repeat(inner_level),
                        escape_inline_markdown(title.trim())
                    ));
                }
                if *screenplay {
                    script.push_str(markdown.trim());
                    script.push_str("\n\n");
                } else {
                    out.push_str(demote_headings(markdown.trim(), inner_level).trim());
                    out.push_str("\n\n");
                }
                previous_was_document = true;
            }
        }
    }
    flush_script(&mut script, &mut out);
    out
}

fn flush_script(script: &mut String, out: &mut String) {
    if !script.trim().is_empty() {
        out.push_str(&screenplay::fenced(script));
    }
    script.clear();
}

pub(super) fn compile_book_markdown(request: &ExportRequest, book: &Book) -> String {
    let full = compile_markdown(request, &book.parts);
    let title_block = compile_markdown(request, &[]);
    let body = full.strip_prefix(title_block.as_str()).unwrap_or(&full);
    let level = if request.title.trim().is_empty() {
        1
    } else {
        2
    };
    let matter = |pages: &[Matter]| -> String {
        pages
            .iter()
            .map(|m| {
                let body = demote_headings(m.markdown.trim(), level);
                match m.kind.style() {
                    MatterStyle::Headed(heading) => {
                        format!("{} {heading}\n\n{}\n\n", "#".repeat(level), body.trim())
                    }
                    _ => format!("{}\n\n", body.trim()),
                }
            })
            .collect()
    };
    format!(
        "{title_block}{}{body}{}",
        matter(&book.front),
        matter(&book.back)
    )
    .trim_end()
    .to_string()
        + "\n"
}

pub(super) fn escape_inline_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '*' | '_' | '[' | ']' | '<' | '>' | '#' | '`' | '~' | '|'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub(super) fn demote_headings(markdown: &str, by: usize) -> String {
    if by == 0 {
        return markdown.to_string();
    }
    let mut out = String::with_capacity(markdown.len() + 16);
    let mut fence: Option<&str> = None;
    for line in markdown.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if indent <= 3 {
            for marker in ["```", "~~~"] {
                if trimmed.starts_with(marker) {
                    fence = match fence {
                        Some(open) if open == marker => None,
                        None => Some(marker),
                        other => other,
                    };
                }
            }
        }
        let hashes = trimmed.chars().take_while(|c| *c == '#').count();
        let is_heading = fence.is_none()
            && indent <= 3
            && (1..=6).contains(&hashes)
            && trimmed[hashes..].starts_with([' ', '\t', '\n', '\r']);
        if is_heading {
            out.push_str(&"#".repeat((hashes + by).min(6)));
            out.push_str(&trimmed[hashes..]);
        } else {
            out.push_str(line);
        }
    }
    out
}
