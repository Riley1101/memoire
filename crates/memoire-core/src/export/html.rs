//! The manuscript as HTML: a standalone page, and the pages an EPUB is made of.

use super::*;

pub(super) fn escape_separator(separator: &str) -> String {
    let trimmed = separator.trim();
    format!("<p class=\"separator\">{}</p>", html_escape(trimmed))
}

pub(super) fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub(super) fn markdown_to_html(markdown: &str, source: PictureSource) -> String {
    let events = screenplay::draw_scripts(clean_events(markdown));
    let events = draw_pictures(events, |picture, file, alt| {
        let alt = html_escape(alt);
        let style = picture
            .width
            .map(|w| format!(" style=\"width: {w}%\""))
            .unwrap_or_default();
        let img = format!(
            "<img src=\"{}\" alt=\"{alt}\"{style}/>",
            source(picture, file)
        );
        Event::InlineHtml(CowStr::from(if !picture.figure {
            img
        } else if alt.is_empty() {
            format!("<span class=\"figure\">{img}</span>")
        } else {
            format!("<span class=\"figure\">{img}<span class=\"caption\">{alt}</span></span>")
        }))
    });
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, events.into_iter());
    out
}

pub(super) fn embedded(_: &Picture, file: &PictureFile) -> String {
    use base64::Engine;
    format!(
        "data:{};base64,{}",
        file.mime(),
        base64::engine::general_purpose::STANDARD.encode(&file.bytes)
    )
}

pub(super) const BOOK_CSS: &str = r#"
body { font-family: Georgia, "Times New Roman", serif; line-height: 1.6; max-width: 38em; margin: 0 auto; padding: 2em 1.5em; }
h1, h2, h3, h4 { line-height: 1.25; font-weight: normal; }
h1.book-title { text-align: center; margin-top: 30vh; font-size: 2.4em; }
p.book-author { text-align: center; font-style: italic; }
p { margin: 0 0 0.9em; }
p.separator { text-align: center; margin: 1.5em 0; letter-spacing: 0.3em; }
blockquote { margin: 1em 2em; font-style: italic; }
pre, code { font-family: Menlo, Consolas, monospace; font-size: 0.85em; }
table { border-collapse: collapse; }
td, th { border: 1px solid #999; padding: 0.25em 0.5em; }
img { max-width: 100%; height: auto; }
.figure { display: block; margin: 1.5em 0; text-align: center; text-indent: 0; }
.figure img { display: block; margin: 0 auto; }
.caption { display: block; margin-top: 0.5em; font-size: 0.9em; font-style: italic; }
section.matter { margin: 3em 0; }
.matter-small { font-size: 0.85em; }
.matter-centered { text-align: center; font-style: italic; margin-top: 25vh; }
h2.matter-heading { text-align: center; }
"#;

pub(super) const PRINT_CSS: &str = r"
@page { margin: 2.5cm; }
@media print {
  body { max-width: none; padding: 0; }
  .page-break { break-before: page; }
  h1, h2, h3 { break-after: avoid; }
}
";

pub(super) fn render_html(request: &ExportRequest, book: &Book) -> String {
    let body_request = ExportRequest {
        title: String::new(),
        author: String::new(),
        ..request.clone()
    };
    let mut body = markdown_to_html(&compile_markdown(&body_request, &book.parts), &mut embedded);

    if request.chapter_page_breaks {
        body = body.replace("<h1>", "<h1 class=\"page-break\">");
    }

    let title = html_escape(request.title.trim());
    let mut front = String::new();
    if !title.is_empty() {
        front.push_str(&format!("<h1 class=\"book-title\">{title}</h1>\n"));
        if !request.author.trim().is_empty() {
            front.push_str(credit_html(book));
            front.push_str(&format!(
                "<p class=\"book-author\">{}</p>\n",
                html_escape(request.author.trim())
            ));
        }
        front.push_str("<div class=\"page-break\"></div>\n");
    }
    for m in &book.front {
        front.push_str(&matter_html(m, &mut embedded));
    }
    for m in &book.back {
        body.push_str(&matter_html(m, &mut embedded));
    }

    format!(
        "<!DOCTYPE html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n<style>{PRINT_CSS}{}</style>\n</head>\n<body>\n{front}{body}</body>\n</html>\n",
        book_css(book)
    )
}

pub(super) fn credit_html(book: &Book) -> &'static str {
    if book.is_screenplay() {
        "<p class=\"book-credit\">Written by</p>\n"
    } else {
        ""
    }
}

pub(super) fn book_css(book: &Book) -> String {
    let mut css = BOOK_CSS.to_string();
    if book.has_screenplay() {
        css.push_str(screenplay::CSS);
    }
    if book.is_screenplay() {
        css.push_str(screenplay::WHOLE_CSS);
    }
    css
}

pub(super) fn matter_html(m: &Matter, source: PictureSource) -> String {
    let (class, heading) = match m.kind.style() {
        MatterStyle::Small => (" matter-small", String::new()),
        MatterStyle::Centered => (" matter-centered", String::new()),
        MatterStyle::Headed(h) => (
            "",
            format!("<h2 class=\"matter-heading\">{}</h2>\n", html_escape(h)),
        ),
    };
    format!(
        "<section class=\"matter matter-{}{class} page-break\">\n{heading}{}</section>\n",
        m.kind.id(),
        markdown_to_html(&m.body(), source)
    )
}
