//! Screenplays in an export, laid out as script pages rather than prose.
//!
//! `compile_markdown` puts a screenplay in the manuscript as a fenced
//! `fountain` block, so its lines reach every format untouched. Each format
//! then draws that block from [`read`]: the elements in order, a cue grouped
//! with its speech, without what Fountain never prints (sections, synopses,
//! notes and the boneyard).
//!
//! The measures are the US script page's: Courier 12pt, six lines to the
//! inch, a six-inch column that starts 1.5 inches from the paper's edge.
//! `memoire-gpui`'s `editor/script.rs` draws the same ones on screen.
//!
//! When every writing in the export is a screenplay the whole file is a
//! script: its own title page, page numbers from the second page, and no
//! prose options (separators, running head, contents, manuscript format).
//! A screenplay among prose keeps the script layout inside the book's pages.

use editor_core::{BlockKind, Inline, InlineContent, MarkSet, ScriptElement};
use pulldown_cmark::{CodeBlockKind, CowStr, Event, Tag, TagEnd};

use super::html::html_escape;
use super::{ExportRequest, Matter, Part};

pub(super) const FENCE: &str = "fountain";

pub(super) const COLUMN_INCHES: f32 = 6.;

pub(crate) enum Piece {
    Line {
        element: ScriptElement,
        content: InlineContent,
        gap: u32,
    },
    Speech {
        cue: InlineContent,
        rows: Vec<(ScriptElement, InlineContent)>,
        gap: u32,
    },
    PageBreak,
}

pub(super) fn indents(element: ScriptElement) -> (f32, f32) {
    match element {
        ScriptElement::Character => (2.2, 0.),
        ScriptElement::Parenthetical => (1.6, 2.5),
        ScriptElement::Dialogue => (1., 1.5),
        _ => (0., 0.),
    }
}

fn lines_around(element: ScriptElement) -> (u32, u32) {
    match element {
        ScriptElement::SceneHeading => (2, 1),
        ScriptElement::Character => (1, 0),
        ScriptElement::Parenthetical | ScriptElement::Dialogue => (0, 0),
        ScriptElement::Action | ScriptElement::Transition | ScriptElement::Centered => (1, 1),
    }
}

pub(crate) fn is_fence(tag: &Tag<'_>) -> bool {
    matches!(tag, Tag::CodeBlock(CodeBlockKind::Fenced(info)) if info.as_ref() == FENCE)
}

pub(super) fn fenced(fountain: &str) -> String {
    let longest = fountain
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}{FENCE}\n{}\n{fence}\n\n", fountain.trim_end())
}

pub(crate) fn read(fountain: &str) -> Vec<Piece> {
    let blocks =
        editor_core::fountain::parse_blocks(&without_notes(fountain), &mut Default::default());
    let mut pieces: Vec<Piece> = Vec::new();
    let mut below = 0;
    for block in blocks {
        let BlockKind::Script { element, content } = block.kind else {
            continue;
        };
        let content = match element {
            ScriptElement::Action => without_outline(&content),
            ScriptElement::Character => without_dual_mark(&content),
            _ => content,
        };
        let text = content.plain_text();
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if element == ScriptElement::Action && text.len() >= 3 && text.chars().all(|c| c == '=') {
            pieces.push(Piece::PageBreak);
            below = 0;
            continue;
        }
        let content = if element.is_upper() {
            uppercase(&content)
        } else {
            content
        };
        let (above, after) = lines_around(element);
        let gap = above.max(below);
        below = after;
        match element {
            ScriptElement::Character => pieces.push(Piece::Speech {
                cue: content,
                rows: Vec::new(),
                gap,
            }),
            ScriptElement::Parenthetical | ScriptElement::Dialogue => match pieces.last_mut() {
                Some(Piece::Speech { rows, .. }) => rows.push((element, content)),
                _ => pieces.push(Piece::Line {
                    element,
                    content,
                    gap,
                }),
            },
            _ => pieces.push(Piece::Line {
                element,
                content,
                gap,
            }),
        }
    }
    pieces
}

fn without_notes(fountain: &str) -> String {
    const CUT: char = '\0';
    let mut kept = String::with_capacity(fountain.len());
    let mut rest = fountain;
    while let Some(at) = [rest.find("/*"), rest.find("[[")]
        .into_iter()
        .flatten()
        .min()
    {
        let (open, inside) = rest[at..].split_at(2);
        let note = open == "[[";
        let end = inside
            .find(if note { "]]" } else { "*/" })
            .filter(|end| !note || !inside[..*end].contains("\n\n"));
        kept.push_str(&rest[..at]);
        match end {
            Some(end) => {
                kept.push(CUT);
                rest = &inside[end + 2..];
            }
            None => {
                kept.push_str(open);
                rest = inside;
            }
        }
    }
    kept.push_str(rest);
    kept.split('\n')
        .filter(|line| !line.contains(CUT) || !line.replace(CUT, "").trim().is_empty())
        .map(|line| line.replace(&format!(" {CUT} "), " ").replace(CUT, ""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn without_outline(content: &InlineContent) -> InlineContent {
    let mut kept: Vec<Inline> = Vec::new();
    for line in content
        .pieces()
        .split(|piece| matches!(piece, Inline::HardBreak))
    {
        let text = InlineContent::new(line.to_vec()).plain_text();
        let text = text.trim_start();
        if text.starts_with('#') || (text.starts_with('=') && !text.starts_with("===")) {
            continue;
        }
        if !kept.is_empty() {
            kept.push(Inline::HardBreak);
        }
        kept.extend_from_slice(line);
    }
    InlineContent::new(kept)
}

fn without_dual_mark(content: &InlineContent) -> InlineContent {
    let mut pieces = content.pieces().to_vec();
    if let Some(Inline::Text { text, .. }) = pieces.last_mut()
        && let Some(name) = text.trim_end().strip_suffix('^')
    {
        *text = name.trim_end().to_string();
    }
    InlineContent::new(pieces)
}

fn uppercase(content: &InlineContent) -> InlineContent {
    let mut pieces = content.pieces().to_vec();
    for piece in &mut pieces {
        if let Inline::Text { text, .. } = piece {
            *text = text.to_uppercase();
        }
    }
    InlineContent::new(pieces)
}

pub(super) fn draw_scripts(events: Vec<Event<'_>>) -> Vec<Event<'_>> {
    let mut out = Vec::with_capacity(events.len());
    let mut open: Option<String> = None;
    for event in events {
        match (&mut open, event) {
            (Some(fountain), Event::Text(text)) => fountain.push_str(&text),
            (Some(_), Event::End(TagEnd::CodeBlock)) => {
                let html = to_html(&open.take().unwrap_or_default());
                out.push(Event::Html(CowStr::from(html)));
            }
            (Some(_), _) => {}
            (None, Event::Start(tag)) if is_fence(&tag) => open = Some(String::new()),
            (None, event) => out.push(event),
        }
    }
    out
}

fn to_html(fountain: &str) -> String {
    let mut out = String::from("<div class=\"script\">\n");
    for piece in read(fountain) {
        match piece {
            Piece::Line {
                element, content, ..
            } => out.push_str(&html_line(element, &content)),
            Piece::Speech { cue, rows, .. } => {
                out.push_str(&html_line(ScriptElement::Character, &cue));
                for (element, content) in &rows {
                    out.push_str(&html_line(*element, content));
                }
            }
            Piece::PageBreak => out.push_str("<div class=\"page-break\"></div>\n"),
        }
    }
    out.push_str("</div>\n");
    out
}

fn html_line(element: ScriptElement, content: &InlineContent) -> String {
    let class = match element {
        ScriptElement::SceneHeading => "scene",
        ScriptElement::Action => "action",
        ScriptElement::Character => "character",
        ScriptElement::Parenthetical => "parenthetical",
        ScriptElement::Dialogue => "dialogue",
        ScriptElement::Transition => "transition",
        ScriptElement::Centered => "centered",
    };
    let mut text = String::new();
    for piece in content.pieces() {
        match piece {
            Inline::Text {
                text: run, marks, ..
            } => {
                let mut run = html_escape(run);
                if marks.contains(MarkSet::ITALIC) {
                    run = format!("<em>{run}</em>");
                }
                if marks.contains(MarkSet::BOLD) {
                    run = format!("<strong>{run}</strong>");
                }
                text.push_str(&run);
            }
            Inline::HardBreak => text.push_str("<br/>"),
            Inline::Image(_) | Inline::Html(_) => {}
        }
    }
    format!("<p class=\"script-{class}\">{text}</p>\n")
}

pub(super) const CSS: &str = r#"
.script { max-width: 36em; margin: 0 auto; font-family: "Courier Prime", "Courier New", Courier, monospace; font-size: 12pt; line-height: 1.15; }
.script p { margin: 0; text-align: left; text-indent: 0; }
.script p.script-scene { margin: 2em 0 1em; break-after: avoid; }
.script p.script-action, .script p.script-centered, .script p.script-transition { margin: 1em 0; }
.script p.script-character { margin: 1em 0 0 36.6%; break-after: avoid; }
.script p.script-parenthetical { margin: 0 41.6% 0 26.6%; break-after: avoid; }
.script p.script-dialogue { margin: 0 25% 0 16.6%; }
.script p.script-dialogue + p.script-action { margin-top: 1em; }
.script p.script-transition { text-align: right; }
.script p.script-centered { text-align: center; }
.script .page-break { break-before: page; }
"#;

pub(super) const WHOLE_CSS: &str = r#"
@page { margin: 1in 1in 1in 1.5in; }
body { max-width: 36em; font-family: "Courier Prime", "Courier New", Courier, monospace; font-size: 12pt; line-height: 1.15; }
h1, h2, h3, h4, h1.book-title { font-size: 1em; text-align: center; text-transform: uppercase; text-decoration: underline; }
p.book-credit, p.book-author { text-align: center; font-style: normal; }
"#;

#[cfg(feature = "pdf")]
pub(crate) const TYPST_RULES: &str = r#"
#let script-column = 432.5pt
#let script-text(body) = {
  set text(font: ("Courier Prime", "Courier New", "Courier", "Liberation Mono", "Nimbus Mono PS", "DejaVu Sans Mono"), size: 12pt, hyphenate: false, top-edge: 0.8em, bottom-edge: -0.2em)
  set par(justify: false, leading: 0pt, spacing: 0pt, first-line-indent: 0pt)
  set smartquote(enabled: false)
  body
}
#let script-line(gap, body, sticky: false, left: 0in, right: 0in, side: start) = script-text(
  block(above: gap * 12pt, below: 0pt, width: script-column, sticky: sticky, inset: (left: left, right: right), align(side, body)),
)
#let script-row(left, right, hang, sticky, body) = block(above: 0pt, below: 0pt, width: 100%, sticky: sticky, inset: (left: left, right: right), par(hanging-indent: hang, body))
#let script-speeches = counter("script-speech")
#let script-speech(gap, cue, again, ..rows) = script-text({
  script-speeches.step()
  context {
    let id = "script-speech-" + str(script-speeches.get().first())
    let (first, last) = (label(id + "-first"), label(id + "-last"))
    let here-with(mark) = {
      let found = query(mark)
      found.len() == 0 or found.first().location().page() == here().page()
    }
    block(above: gap * 12pt, below: 0pt, width: script-column, grid(
      columns: 100%,
      grid.header(repeat: true, pad(left: 2.2in, context if here-with(first) { cue } else { again })),
      [#metadata(none)#first] + rows.pos().join() + [#metadata(none)#last],
      grid.footer(repeat: true, block(height: 12pt, pad(left: 2.2in, context if not here-with(last) [(MORE)]))),
    ))
  }
})
"#;

#[cfg(feature = "pdf")]
pub(crate) fn to_typst(fountain: &str) -> String {
    let mut out = String::new();
    let mut after_speech = false;
    for piece in read(fountain) {
        let spacing = |gap: u32| gap.saturating_sub(u32::from(after_speech));
        match &piece {
            Piece::Line {
                element,
                content,
                gap,
            } => out.push_str(&typst_line(*element, content, spacing(*gap))),
            Piece::Speech { cue, rows, gap } if rows.is_empty() => {
                out.push_str(&typst_line(ScriptElement::Character, cue, spacing(*gap)));
            }
            Piece::Speech { cue, rows, gap } => {
                out.push_str(&format!(
                    "#script-speech({}, [{}], [{}]",
                    spacing(*gap),
                    typst_inline(cue),
                    crate::pdf::escape_text(&continued(cue)),
                ));
                for (element, content) in rows {
                    let (left, right) = indents(*element);
                    let aside = *element == ScriptElement::Parenthetical;
                    let hang = if aside { "7.2pt" } else { "0pt" };
                    out.push_str(&format!(
                        ", script-row({left}in, {right}in, {hang}, {aside}, [{}])",
                        typst_inline(content)
                    ));
                }
                out.push_str(")\n");
            }
            Piece::PageBreak => out.push_str("#pagebreak(weak: true)\n"),
        }
        after_speech = matches!(&piece, Piece::Speech { rows, .. } if !rows.is_empty());
    }
    out.push('\n');
    out
}

#[cfg(feature = "pdf")]
fn typst_line(element: ScriptElement, content: &InlineContent, gap: u32) -> String {
    let (left, right) = indents(element);
    let sticky = matches!(
        element,
        ScriptElement::SceneHeading | ScriptElement::Character
    );
    let side = match element {
        ScriptElement::Transition => "end",
        ScriptElement::Centered => "center",
        _ => "start",
    };
    format!(
        "#script-line({gap}, sticky: {sticky}, left: {left}in, right: {right}in, side: {side}, [{}])\n",
        typst_inline(content)
    )
}

#[cfg(feature = "pdf")]
fn continued(cue: &InlineContent) -> String {
    let cue = cue.plain_text();
    if cue.replace('’', "'").contains("(CONT'D)") {
        cue
    } else {
        format!("{} (CONT'D)", cue.trim_end())
    }
}

#[cfg(feature = "pdf")]
fn typst_inline(content: &InlineContent) -> String {
    let mut out = String::new();
    for piece in content.pieces() {
        match piece {
            Inline::Text { text, marks, .. } => {
                let mut run = crate::pdf::escape_text(text);
                if marks.contains(MarkSet::ITALIC) {
                    run = format!("#emph[{run}];");
                }
                if marks.contains(MarkSet::BOLD) {
                    run = format!("#strong[{run}];");
                }
                out.push_str(&run);
            }
            Inline::HardBreak => out.push_str("#linebreak();"),
            Inline::Image(_) | Inline::Html(_) => {}
        }
    }
    out
}

pub(super) fn compile_fountain(
    request: &ExportRequest,
    parts: &[Part],
    front: &[Matter],
    back: &[Matter],
) -> String {
    let one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut title = one_line(&request.title);
    if title.is_empty() {
        title = "Untitled".into();
    }
    let mut out = format!("Title: {title}\n");
    let author = one_line(&request.author);
    if !author.is_empty() {
        out.push_str(&format!("Credit: Written by\nAuthor: {author}\n"));
    }
    out.push('\n');
    for page in front {
        out.push_str(&format!("{}\n\n===\n\n", page.markdown.trim()));
    }
    for part in parts {
        match part {
            Part::Heading { level, text } => {
                out.push_str(&format!(
                    "{} {}\n\n",
                    "#".repeat(*level as usize),
                    one_line(text)
                ));
            }
            Part::Document {
                title, markdown, ..
            } => {
                if let Some(title) = title.as_deref().filter(|t| !t.trim().is_empty()) {
                    out.push_str(&format!("# {}\n\n", one_line(title)));
                }
                out.push_str(markdown.trim());
                out.push_str("\n\n");
            }
        }
    }
    for page in back {
        out.push_str(&format!("===\n\n{}\n\n", page.markdown.trim()));
    }
    out.trim_end().to_string() + "\n"
}
