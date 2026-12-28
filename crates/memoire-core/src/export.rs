//! Compiles writings into a single manuscript: DOCX, PDF, EPUB, standalone
//! HTML, or one combined Markdown file.
//!
//! The app decides what goes in and in which order (it already knows the
//! binder tree as the writer sees it) and sends a flat list of items: folder
//! headings and documents. This module reads the documents and renders them.

use pulldown_cmark::{CowStr, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use std::path::{Component, Path, PathBuf};

use crate::error::ExportError;

mod docx;
mod epub;
mod events;
mod html;
mod markdown;

use docx::render_docx;
use epub::render_epub;
use events::*;
pub(crate) use events::{Picture, PictureFile};
use html::*;
use markdown::*;

const DOC_REF_PREFIX: &str = "#writing/";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Docx,
    Epub,
    Html,
    Markdown,
    Pdf,
}

impl ExportFormat {
    fn extension(self) -> &'static str {
        match self {
            ExportFormat::Docx => "docx",
            ExportFormat::Epub => "epub",
            ExportFormat::Html => "html",
            ExportFormat::Markdown => "md",
            ExportFormat::Pdf => "pdf",
        }
    }
}

#[derive(Debug, Clone)]
pub enum ExportItem {
    Heading { level: u8, text: String },
    Document { name: String, title: Option<String> },
}

#[derive(Debug, Clone)]
pub struct ExportRequest {
    pub format: ExportFormat,
    pub title: String,
    pub author: String,
    pub items: Vec<ExportItem>,
    pub scene_separator: String,
    pub manuscript_format: bool,
    pub chapter_page_breaks: bool,
    pub page_size: PageSize,
    pub lang: Option<String>,
    pub chapter_heading: String,
    pub exclude_statuses: Vec<String>,
    pub table_of_contents: bool,
    pub running_head: bool,
    pub front_matter: Vec<MatterItem>,
    pub back_matter: Vec<MatterItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatterKind {
    Copyright,
    Dedication,
    Epigraph,
    Foreword,
    Afterword,
    Acknowledgments,
    AboutTheAuthor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MatterStyle {
    Small,
    Centered,
    Headed(&'static str),
}

impl MatterKind {
    fn style(self) -> MatterStyle {
        match self {
            MatterKind::Copyright => MatterStyle::Small,
            MatterKind::Dedication | MatterKind::Epigraph => MatterStyle::Centered,
            MatterKind::Foreword => MatterStyle::Headed("Foreword"),
            MatterKind::Afterword => MatterStyle::Headed("Afterword"),
            MatterKind::Acknowledgments => MatterStyle::Headed("Acknowledgments"),
            MatterKind::AboutTheAuthor => MatterStyle::Headed("About the Author"),
        }
    }

    fn id(self) -> &'static str {
        match self {
            MatterKind::Copyright => "copyright",
            MatterKind::Dedication => "dedication",
            MatterKind::Epigraph => "epigraph",
            MatterKind::Foreword => "foreword",
            MatterKind::Afterword => "afterword",
            MatterKind::Acknowledgments => "acknowledgments",
            MatterKind::AboutTheAuthor => "about-the-author",
        }
    }

    fn epub_reftype(self) -> epub_builder::ReferenceType {
        use epub_builder::ReferenceType as R;
        match self {
            MatterKind::Copyright => R::Copyright,
            MatterKind::Dedication => R::Dedication,
            MatterKind::Epigraph => R::Epigraph,
            MatterKind::Foreword => R::Foreword,
            MatterKind::Afterword => R::Text,
            MatterKind::Acknowledgments => R::Acknowledgements,
            MatterKind::AboutTheAuthor => R::Colophon,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MatterItem {
    pub kind: MatterKind,
    pub text: String,
    pub name: Option<String>,
}

#[derive(Debug, Clone)]
struct Matter {
    kind: MatterKind,
    markdown: String,
}

impl Matter {
    fn body(&self) -> String {
        demote_headings(self.markdown.trim(), 1)
    }
}

impl ExportRequest {
    fn running_head_text(&self) -> Option<String> {
        if !self.running_head {
            return None;
        }
        let surname = self.author.split_whitespace().last().unwrap_or("");
        let title = self.title.trim().to_uppercase();
        Some(
            [surname, title.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" / "),
        )
    }

    fn language(&self) -> &str {
        self.lang
            .as_deref()
            .map(str::trim)
            .filter(|l| (2..=3).contains(&l.len()) && l.chars().all(|c| c.is_ascii_lowercase()))
            .unwrap_or("en")
    }
}

#[derive(Clone)]
enum Part {
    Heading {
        level: u8,
        text: String,
    },
    Document {
        title: Option<String>,
        label: String,
        markdown: String,
        status: Option<String>,
    },
}

fn safe_join(content_dir: &Path, name: &str) -> Result<PathBuf, ExportError> {
    let relative = Path::new(name);
    let escapes = relative
        .components()
        .any(|c| !matches!(c, Component::Normal(_)));
    if escapes {
        return Err(ExportError::InvalidName(name.to_owned()));
    }
    Ok(content_dir.join(relative))
}

pub fn strip_front_matter(markdown: &str) -> &str {
    editor_core::frontmatter::body(markdown).trim_start_matches(['\r', '\n'])
}

fn load_parts(content_dir: &Path, items: &[ExportItem]) -> Result<Vec<Part>, ExportError> {
    items
        .iter()
        .map(|item| match item {
            ExportItem::Heading { level, text } => Ok(Part::Heading {
                level: (*level).clamp(1, 6),
                text: text.clone(),
            }),
            ExportItem::Document { name, title } => {
                let path = safe_join(content_dir, name)?;
                let markdown =
                    crate::disk::read_to_string(&path).map_err(ExportError::read(&path))?;
                let status = front_matter_value(&markdown, "status");
                let markdown = crate::images::absolutize(
                    path.parent().unwrap_or(content_dir),
                    strip_front_matter(&markdown),
                );
                let label = Path::new(name)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                Ok(Part::Document {
                    title: title.clone(),
                    label,
                    markdown,
                    status,
                })
            }
        })
        .collect()
}

fn load_matter(
    request: &ExportRequest,
    content_dir: &Path,
    items: &[MatterItem],
) -> Result<Vec<Matter>, ExportError> {
    let year = chrono::Local::now().format("%Y").to_string();
    let mut out = Vec::new();
    for item in items {
        let text = match item.name.as_deref().filter(|n| !n.is_empty()) {
            Some(name) => {
                let path = safe_join(content_dir, name)?;
                let markdown =
                    crate::disk::read_to_string(&path).map_err(ExportError::read(&path))?;
                crate::images::absolutize(
                    path.parent().unwrap_or(content_dir),
                    strip_front_matter(&markdown),
                )
            }
            None => item.text.clone(),
        };
        let markdown = text
            .replace("{year}", &year)
            .replace("{author}", request.author.trim())
            .replace("{title}", request.title.trim());
        if !markdown.trim().is_empty() {
            out.push(Matter {
                kind: item.kind,
                markdown,
            });
        }
    }
    Ok(out)
}

struct Book {
    parts: Vec<Part>,
    front: Vec<Matter>,
    back: Vec<Matter>,
}

fn load_book(request: &ExportRequest, content_dir: &Path) -> Result<Book, ExportError> {
    Ok(Book {
        parts: load_manuscript(request, content_dir)?,
        front: load_matter(request, content_dir, &request.front_matter)?,
        back: load_matter(request, content_dir, &request.back_matter)?,
    })
}

fn load_manuscript(request: &ExportRequest, content_dir: &Path) -> Result<Vec<Part>, ExportError> {
    let mut parts = load_parts(content_dir, &request.items)?;
    let excluded: Vec<String> = request
        .exclude_statuses
        .iter()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if !excluded.is_empty() {
        parts.retain(|part| match part {
            Part::Document {
                status: Some(status),
                ..
            } => !excluded.contains(&status.trim().to_lowercase()),
            _ => true,
        });
        parts = drop_empty_headings(parts);
        if !parts.iter().any(|p| matches!(p, Part::Document { .. })) {
            return Err(ExportError::NothingToExport);
        }
    }
    apply_chapter_headings(&request.chapter_heading, &mut parts);
    Ok(parts)
}

pub fn front_matter_value(markdown: &str, key: &str) -> Option<String> {
    let rest = strip_front_matter(markdown);
    if rest.len() == markdown.len() {
        return None;
    }
    let block = &markdown[..markdown.len() - rest.len()];
    let raw = block.lines().find_map(|line| {
        let (k, v) = line.split_once(':')?;
        (k == key).then_some(v.trim())
    })?;
    let value = if raw.starts_with('"') {
        serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.trim_matches('"').to_string())
    } else if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        raw[1..raw.len() - 1].replace("''", "'")
    } else {
        raw.to_string()
    };
    Some(value).filter(|v| !v.trim().is_empty())
}

fn section_end(parts: &[Part], i: usize, level: u8) -> usize {
    parts[i + 1..]
        .iter()
        .position(|p| matches!(p, Part::Heading { level: l, .. } if *l <= level))
        .map_or(parts.len(), |offset| i + 1 + offset)
}

fn drop_empty_headings(parts: Vec<Part>) -> Vec<Part> {
    let keep: Vec<bool> = (0..parts.len())
        .map(|i| match &parts[i] {
            Part::Heading { level, .. } => parts[i + 1..section_end(&parts, i, *level)]
                .iter()
                .any(|p| matches!(p, Part::Document { .. })),
            Part::Document { .. } => true,
        })
        .collect();
    parts
        .into_iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(p))
        .collect()
}

fn apply_chapter_headings(template: &str, parts: &mut [Part]) {
    if template.trim().is_empty() {
        return;
    }
    let has_headings = parts.iter().any(|p| matches!(p, Part::Heading { .. }));
    let mut n = 0;
    for i in 0..parts.len() {
        let is_chapter = match &parts[i] {
            Part::Heading { level, .. } => !parts[i + 1..section_end(parts, i, *level)]
                .iter()
                .any(|p| matches!(p, Part::Heading { .. })),
            Part::Document { .. } => !has_headings,
        };
        if !is_chapter {
            continue;
        }
        n += 1;
        match &mut parts[i] {
            Part::Heading { text, .. } => *text = chapter_heading(template, n, text),
            Part::Document { title, label, .. } => {
                let name = title
                    .as_deref()
                    .filter(|t| !t.trim().is_empty())
                    .unwrap_or(label);
                *title = Some(chapter_heading(template, n, name));
            }
        }
    }
}

fn toc_entries(parts: &[Part]) -> Vec<(usize, String)> {
    let headings: Vec<(usize, String)> = parts
        .iter()
        .filter_map(|p| match p {
            Part::Heading { level, text } => Some((*level as usize, text.clone())),
            Part::Document { .. } => None,
        })
        .collect();
    if !headings.is_empty() {
        return headings;
    }
    parts
        .iter()
        .filter_map(|p| match p {
            Part::Document {
                title: Some(title), ..
            } if !title.trim().is_empty() => Some((1, title.trim().to_string())),
            _ => None,
        })
        .collect()
}

fn chapter_heading(template: &str, n: usize, name: &str) -> String {
    let heading = template
        .replace("{n}", &n.to_string())
        .replace("{word}", &number_word(n))
        .replace("{roman}", &roman(n))
        .replace("{title}", name.trim());
    let heading = heading.trim();
    if heading.is_empty() {
        name.to_string()
    } else {
        heading.to_string()
    }
}

fn number_word(n: usize) -> String {
    const ONES: [&str; 20] = [
        "Zero",
        "One",
        "Two",
        "Three",
        "Four",
        "Five",
        "Six",
        "Seven",
        "Eight",
        "Nine",
        "Ten",
        "Eleven",
        "Twelve",
        "Thirteen",
        "Fourteen",
        "Fifteen",
        "Sixteen",
        "Seventeen",
        "Eighteen",
        "Nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "Twenty", "Thirty", "Forty", "Fifty", "Sixty", "Seventy", "Eighty", "Ninety",
    ];
    match n {
        0..=19 => ONES[n].to_string(),
        20..=99 if n.is_multiple_of(10) => TENS[n / 10].to_string(),
        20..=99 => format!("{}-{}", TENS[n / 10], ONES[n % 10]),
        _ => n.to_string(),
    }
}

fn roman(mut n: usize) -> String {
    if n == 0 || n > 3999 {
        return n.to_string();
    }
    const NUMERALS: [(usize, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, numeral) in NUMERALS {
        while n >= value {
            out.push_str(numeral);
            n -= value;
        }
    }
    out
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PageSize {
    #[default]
    A4,
    Letter,
}

#[cfg(feature = "pdf")]
fn render_pdf(request: &ExportRequest, book: &Book) -> Result<Vec<u8>, ExportError> {
    let parts = &book.parts;
    let body_request = ExportRequest {
        title: String::new(),
        author: String::new(),
        ..request.clone()
    };
    let markdown = compile_markdown(&body_request, parts);
    let mut pictures = Vec::new();
    let mut body = crate::pdf::events_to_typst(clean_events(&markdown), &mut pictures);
    for m in &book.back {
        body.push_str(&matter_typst(m, &mut pictures));
    }
    let front: String = book
        .front
        .iter()
        .map(|m| matter_typst(m, &mut pictures))
        .collect();
    let layout = crate::pdf::PdfLayout {
        title: request.title.trim(),
        author: request.author.trim(),
        page_size: request.page_size,
        manuscript: request.manuscript_format,
        chapter_page_breaks: request.chapter_page_breaks,
        lang: request.language(),
        toc_depth: request
            .table_of_contents
            .then(|| toc_entries(parts).iter().map(|(level, _)| *level).max())
            .flatten(),
        running_head: request.running_head_text(),
        front: &front,
    };
    crate::pdf::typeset(&layout, &body, pictures)
}

#[cfg(feature = "pdf")]
fn matter_typst(m: &Matter, pictures: &mut crate::pdf::Pictures) -> String {
    let body = crate::pdf::events_to_typst(clean_events(&m.body()), pictures);
    match m.kind.style() {
        MatterStyle::Small => format!(
            "#page(header: none, footer: none)[#v(1fr)\n#set text(size: 0.85em)\n#set par(first-line-indent: 0em, justify: false)\n{body}]\n\n"
        ),
        MatterStyle::Centered => format!(
            "#page(header: none, footer: none)[#v(25%)\n#set align(center)\n#set text(style: \"italic\")\n#set par(first-line-indent: 0em, justify: false)\n{body}]\n\n"
        ),
        MatterStyle::Headed(heading) => format!(
            "#pagebreak(weak: true)\n#align(center, text(size: 1.6em)[{}])\n#v(1.5em)\n{body}\n#pagebreak(weak: true)\n\n",
            crate::pdf::escape_text(heading)
        ),
    }
}

fn file_stem(title: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|c| {
            if "/\\:*?\"<>|".contains(c) || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned
        .trim_matches(|c: char| c == '.' || c.is_whitespace())
        .to_string();
    if cleaned.is_empty() {
        "Untitled".to_string()
    } else {
        cleaned
    }
}

fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let file = |stem: &str| dir.join(format!("{stem}.{ext}"));
    file(&crate::library::first_free(stem, |stem| {
        crate::disk::exists(file(stem))
    }))
}

const COMPILE_SETTINGS_FILE: &str = ".compile.json";

fn compile_settings_path(content_dir: &Path, binder: &str) -> Result<PathBuf, ExportError> {
    if binder.is_empty() || binder.contains(['/', '\\']) {
        return Err(ExportError::InvalidBinder(binder.to_owned()));
    }
    Ok(safe_join(content_dir, binder)?.join(COMPILE_SETTINGS_FILE))
}

pub fn read_compile_settings(
    content_dir: &Path,
    binder: &str,
) -> Result<Option<String>, ExportError> {
    let path = compile_settings_path(content_dir, binder)?;
    match crate::disk::read_to_string(&path) {
        Ok(json) => Ok(Some(json)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(ExportError::read(&path)(e)),
    }
}

pub fn write_compile_settings(
    content_dir: &Path,
    binder: &str,
    settings: &serde_json::Value,
) -> Result<(), ExportError> {
    if !settings.is_object() {
        return Err(ExportError::SettingsNotObject);
    }
    let path = compile_settings_path(content_dir, binder)?;
    if !path.parent().is_some_and(Path::is_dir) {
        return Err(ExportError::NoBinder(binder.to_owned()));
    }
    let json = serde_json::to_string_pretty(settings)?;
    crate::disk::write(&path, json + "\n").map_err(ExportError::write(&path))
}

pub fn export(
    request: &ExportRequest,
    content_dir: &Path,
    out_dir: &Path,
) -> Result<PathBuf, ExportError> {
    let bytes = render(request, &load_book(request, content_dir)?)?;
    crate::disk::create_dir_all(out_dir).map_err(ExportError::write(out_dir))?;
    let path = unique_path(
        out_dir,
        &file_stem(&request.title),
        request.format.extension(),
    );
    crate::disk::write(&path, bytes).map_err(ExportError::write(&path))?;
    Ok(path)
}

fn render(request: &ExportRequest, book: &Book) -> Result<Vec<u8>, ExportError> {
    Ok(match request.format {
        ExportFormat::Html => render_html(request, book).into_bytes(),
        ExportFormat::Markdown => compile_book_markdown(request, book).into_bytes(),
        ExportFormat::Docx => render_docx(request, book)?,
        ExportFormat::Epub => render_epub(request, book)?,
        #[cfg(feature = "pdf")]
        ExportFormat::Pdf => render_pdf(request, book)?,
        #[cfg(not(feature = "pdf"))]
        ExportFormat::Pdf => {
            return Err(ExportError::Pdf("PDF export isn't in this build.".into()));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn exported_pictures_keep_their_description_without_its_width() {
        let html = markdown_to_html(
            "![The *quay* at dawn|50%](Images/q.png)\n\n![|33%](x.png)\n\n![a|b](y.png)\n",
            &mut embedded,
        );
        assert!(html.contains("<em>quay</em> at dawn</p>"), "got {html}");
        assert!(!html.contains('%'), "got {html}");
        assert!(html.contains("<p>a|b</p>"), "got {html}");
    }

    fn request(format: ExportFormat, items: Vec<ExportItem>) -> ExportRequest {
        ExportRequest {
            format,
            title: "My Novel".into(),
            author: "A. Writer".into(),
            items,
            scene_separator: "* * *".into(),
            manuscript_format: true,
            chapter_page_breaks: true,
            page_size: Default::default(),
            lang: None,
            chapter_heading: String::new(),
            exclude_statuses: Vec::new(),
            table_of_contents: false,
            running_head: false,
            front_matter: Vec::new(),
            back_matter: Vec::new(),
        }
    }

    fn sample(dir: &Path) -> Vec<ExportItem> {
        std::fs::create_dir_all(dir.join("Novel/Chapter 1")).unwrap();
        std::fs::write(
            dir.join("Novel/Chapter 1/Scene 1.md"),
            "It was a **dark** and _stormy_ night. See [Scene 2](#writing/Novel/Chapter%201/Scene%202.md).\n\n- one\n- two\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("Novel/Chapter 1/Scene 2.md"),
            "> A quote <b>raw</b>\n\n```\ncode & more\n```\n",
        )
        .unwrap();
        vec![
            ExportItem::Heading {
                level: 1,
                text: "Chapter 1".into(),
            },
            ExportItem::Document {
                name: "Novel/Chapter 1/Scene 1.md".into(),
                title: None,
            },
            ExportItem::Document {
                name: "Novel/Chapter 1/Scene 2.md".into(),
                title: Some("Scene 2".into()),
            },
        ]
    }

    #[test]
    fn markdown_compile_orders_and_separates() {
        let dir = tempdir().unwrap();
        let items = sample(dir.path());
        let req = request(ExportFormat::Markdown, items);
        let parts = load_parts(dir.path(), &req.items).unwrap();
        let md = compile_markdown(&req, &parts);
        let chapter = md.find("## Chapter 1").unwrap();
        let scene1 = md.find("dark").unwrap();
        let separator = md.find("<p class=\"separator\">* * *</p>").unwrap();
        let scene2 = md.find("### Scene 2").unwrap();
        assert!(chapter < scene1 && scene1 < separator && separator < scene2);
    }

    #[test]
    fn html_drops_internal_links_and_escapes_raw_html() {
        let dir = tempdir().unwrap();
        let req = request(ExportFormat::Html, sample(dir.path()));
        let html = render_html(&req, &load_book(&req, dir.path()).unwrap());
        assert!(!html.contains("#writing/"));
        assert!(html.contains("Scene 2"));
        assert!(html.contains("&lt;b&gt;raw"));
        assert!(html.contains("<strong>dark</strong>"));
        assert!(html.contains("class=\"separator\""));
    }

    #[test]
    fn blank_lines_kept_as_html_are_not_printed_as_text() {
        let mut html = String::new();
        let events = clean_events("One<br>two\n\n<br />\n\nThree\n");
        pulldown_cmark::html::push_html(&mut html, events.into_iter());
        assert!(!html.contains("&lt;br"), "{html}");
        assert_eq!(html.matches("<br").count(), 1, "{html}");
        assert!(html.contains("Three"));
    }

    #[test]
    fn writes_every_format() {
        let dir = tempdir().unwrap();
        let out = tempdir().unwrap();
        let items = sample(dir.path());
        for format in [
            ExportFormat::Docx,
            ExportFormat::Epub,
            ExportFormat::Html,
            ExportFormat::Markdown,
            #[cfg(feature = "pdf")]
            ExportFormat::Pdf,
        ] {
            let path = export(&request(format, items.clone()), dir.path(), out.path()).unwrap();
            assert!(path.exists(), "{format:?} not written");
            assert!(std::fs::metadata(&path).unwrap().len() > 0);
        }
        let docx = std::fs::read(out.path().join("My Novel.docx")).unwrap();
        assert_eq!(&docx[..2], b"PK");
        let epub = std::fs::read(out.path().join("My Novel.epub")).unwrap();
        assert_eq!(&epub[..2], b"PK");
    }

    #[test]
    fn second_export_gets_a_new_name() {
        let dir = tempdir().unwrap();
        let out = tempdir().unwrap();
        let items = sample(dir.path());
        let a = export(
            &request(ExportFormat::Markdown, items.clone()),
            dir.path(),
            out.path(),
        )
        .unwrap();
        let b = export(
            &request(ExportFormat::Markdown, items),
            dir.path(),
            out.path(),
        )
        .unwrap();
        assert_ne!(a, b);
        assert!(b.ends_with("My Novel 2.md"));
    }

    #[test]
    fn front_matter_is_not_exported() {
        assert_eq!(
            strip_front_matter("---\nstatus: \"Done\"\n---\n\nBody"),
            "Body"
        );
        assert_eq!(strip_front_matter("---\ntags:\n  - a\n---\nBody"), "Body");
        assert_eq!(
            strip_front_matter("---\n\nNot metadata\n---\n"),
            "---\n\nNot metadata\n---\n"
        );
        let prose = "---\ntitle: x\nSome prose here.\n---\nMore";
        assert_eq!(strip_front_matter(prose), prose);
        assert_eq!(strip_front_matter("Plain"), "Plain");
    }

    #[test]
    fn headings_in_writings_sit_below_structure() {
        let md = "# Inside\n\n```\n# not a heading\n```\n\n#hashtag\n\n###### Deep";
        let out = demote_headings(md, 2);
        assert!(out.starts_with("### Inside"), "{out}");
        assert!(out.contains("\n# not a heading\n"), "{out}");
        assert!(out.contains("#hashtag"), "{out}");
        assert!(out.contains("###### Deep"), "{out}");
    }

    #[test]
    fn folder_names_are_escaped() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("a.md"), "# Scene heading\n\nText").unwrap();
        let items = vec![
            ExportItem::Heading {
                level: 1,
                text: "Part *One* <draft>".into(),
            },
            ExportItem::Document {
                name: "a.md".into(),
                title: None,
            },
        ];
        let req = ExportRequest {
            title: String::new(),
            ..request(ExportFormat::Markdown, items)
        };
        let parts = load_parts(dir.path(), &req.items).unwrap();
        let md = compile_markdown(&req, &parts);
        assert!(md.starts_with("# Part \\*One\\* \\<draft\\>"), "{md}");
        assert!(md.contains("## Scene heading"), "{md}");
    }

    fn headings(parts: &[Part]) -> Vec<String> {
        parts
            .iter()
            .filter_map(|p| match p {
                Part::Heading { text, .. } => Some(text.clone()),
                Part::Document { title, .. } => title.clone(),
            })
            .collect()
    }

    #[test]
    fn chapter_headings_number_innermost_folders() {
        let dir = tempdir().unwrap();
        for f in ["a.md", "b.md", "c.md"] {
            std::fs::write(dir.path().join(f), "Text").unwrap();
        }
        let doc = |n: &str| ExportItem::Document {
            name: n.into(),
            title: None,
        };
        let items = vec![
            ExportItem::Heading {
                level: 1,
                text: "Part One".into(),
            },
            ExportItem::Heading {
                level: 2,
                text: "Arrival".into(),
            },
            doc("a.md"),
            ExportItem::Heading {
                level: 2,
                text: "Storm".into(),
            },
            doc("b.md"),
            ExportItem::Heading {
                level: 1,
                text: "Part Two".into(),
            },
            ExportItem::Heading {
                level: 2,
                text: "After".into(),
            },
            doc("c.md"),
        ];
        let req = ExportRequest {
            chapter_heading: "Chapter {word} ({roman}): {title}".into(),
            ..request(ExportFormat::Markdown, items)
        };
        let parts = load_manuscript(&req, dir.path()).unwrap();
        assert_eq!(
            headings(&parts),
            [
                "Part One",
                "Chapter One (I): Arrival",
                "Chapter Two (II): Storm",
                "Part Two",
                "Chapter Three (III): After"
            ]
        );
    }

    #[test]
    fn chapter_headings_without_folders_use_writings() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("Opening.md"), "Text").unwrap();
        std::fs::write(dir.path().join("b.md"), "Text").unwrap();
        let items = vec![
            ExportItem::Document {
                name: "Opening.md".into(),
                title: None,
            },
            ExportItem::Document {
                name: "b.md".into(),
                title: Some("The Road".into()),
            },
        ];
        let req = ExportRequest {
            chapter_heading: "{n}. {title}".into(),
            ..request(ExportFormat::Markdown, items)
        };
        let parts = load_manuscript(&req, dir.path()).unwrap();
        assert_eq!(headings(&parts), ["1. Opening", "2. The Road"]);
    }

    #[test]
    fn status_filter_drops_writings_and_empty_folders() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("a.md"), "---\nstatus: \"Done\"\n---\nKeep").unwrap();
        std::fs::write(
            dir.path().join("b.md"),
            "---\nsynopsis: x\nstatus: to do\n---\nSkip",
        )
        .unwrap();
        std::fs::write(dir.path().join("c.md"), "No metadata").unwrap();
        let items = vec![
            ExportItem::Heading {
                level: 1,
                text: "One".into(),
            },
            ExportItem::Document {
                name: "a.md".into(),
                title: None,
            },
            ExportItem::Heading {
                level: 1,
                text: "Two".into(),
            },
            ExportItem::Heading {
                level: 2,
                text: "Inner".into(),
            },
            ExportItem::Document {
                name: "b.md".into(),
                title: None,
            },
            ExportItem::Heading {
                level: 1,
                text: "Three".into(),
            },
            ExportItem::Document {
                name: "c.md".into(),
                title: None,
            },
        ];
        let req = ExportRequest {
            exclude_statuses: vec!["To Do".into()],
            chapter_heading: "Chapter {n}".into(),
            ..request(ExportFormat::Markdown, items)
        };
        let parts = load_manuscript(&req, dir.path()).unwrap();
        assert_eq!(headings(&parts), ["Chapter 1", "Chapter 2"]);
        let md = compile_markdown(&req, &parts);
        assert!(
            md.contains("Keep") && md.contains("No metadata") && !md.contains("Skip"),
            "{md}"
        );

        let all_out = ExportRequest {
            exclude_statuses: vec!["done".into(), "to do".into()],
            ..req
        };
        let only_meta = ExportRequest {
            items: all_out.items[..5].to_vec(),
            ..all_out
        };
        assert!(load_manuscript(&only_meta, dir.path()).is_err());
    }

    #[test]
    fn number_formats() {
        assert_eq!(number_word(21), "Twenty-One");
        assert_eq!(number_word(40), "Forty");
        assert_eq!(number_word(120), "120");
        assert_eq!(roman(1994), "MCMXCIV");
        assert_eq!(
            front_matter_value("---\nstatus: 'It''s done'\n---\nx", "status").as_deref(),
            Some("It's done")
        );
        assert_eq!(front_matter_value("No block", "status"), None);
    }

    fn pictured(dir: &Path) -> Vec<ExportItem> {
        let images = dir.join("Novel/Images");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::create_dir_all(dir.join("Novel/Part One")).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(8, 4)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(images.join("quay.png"), png.into_inner()).unwrap();
        std::fs::write(
            dir.join("Novel/Part One/Harbour.md"),
            "The boats came in.\n\n![The *quay* at dawn|50%](../Images/quay.png)\n\nA gull ![](../Images/quay.png) cried.\n\n![Lost](../Images/gone.png)\n\n![Far](https://example.com/x.png)\n",
        )
        .unwrap();
        vec![ExportItem::Document {
            name: "Novel/Part One/Harbour.md".into(),
            title: None,
        }]
    }

    #[test]
    fn pictures_go_into_every_format() {
        let dir = tempdir().unwrap();
        let out = tempdir().unwrap();
        let items = pictured(dir.path());

        let html = render_html(
            &request(ExportFormat::Html, items.clone()),
            &load_book(&request(ExportFormat::Html, items.clone()), dir.path()).unwrap(),
        );
        assert_eq!(
            html.matches("src=\"data:image/png;base64,").count(),
            2,
            "{html}"
        );
        assert!(html.contains("style=\"width: 50%\""));
        assert!(
            html.contains("<span class=\"caption\">The quay at dawn</span>"),
            "{html}"
        );
        assert!(
            html.contains("<p>Lost</p>") && html.contains("<p>Far</p>"),
            "{html}"
        );

        let epub = std::fs::read(
            export(
                &request(ExportFormat::Epub, items.clone()),
                dir.path(),
                out.path(),
            )
            .unwrap(),
        )
        .unwrap();
        let chapter = unzip(&epub, "OEBPS/chapter_001.xhtml");
        assert!(
            chapter.contains("src=\"images/picture-1.png\""),
            "{chapter}"
        );
        assert!(!chapter.contains("picture-2"), "one file for one picture");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&epub)).unwrap();
        assert!(archive.by_name("OEBPS/images/picture-1.png").is_ok());

        let docx = std::fs::read(
            export(
                &request(ExportFormat::Docx, items.clone()),
                dir.path(),
                out.path(),
            )
            .unwrap(),
        )
        .unwrap();
        let document = unzip(&docx, "word/document.xml");
        assert_eq!(document.matches("<pic:pic").count(), 2, "{document}");
        assert!(document.contains("The quay at dawn"));

        #[cfg(feature = "pdf")]
        {
            let pdf = std::fs::read(
                export(
                    &request(ExportFormat::Pdf, items.clone()),
                    dir.path(),
                    out.path(),
                )
                .unwrap(),
            )
            .unwrap();
            assert!(
                pdf.windows(13)
                    .any(|w| w == b"/Subtype /Ima" || w == b"/Subtype/Imag")
            );
        }

        let markdown = std::fs::read_to_string(
            export(
                &request(ExportFormat::Markdown, items),
                dir.path(),
                out.path(),
            )
            .unwrap(),
        )
        .unwrap();
        let file = dir.path().join("Novel/Images/quay.png");
        assert!(
            markdown.contains(&format!(
                "|50%]({})",
                file.to_string_lossy().replace('\\', "/")
            )),
            "{markdown}"
        );
    }

    fn unzip(bytes: &[u8], name: &str) -> String {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut file = archive.by_name(name).unwrap();
        let mut out = String::new();
        std::io::Read::read_to_string(&mut file, &mut out).unwrap();
        out
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn contents_and_running_heads() {
        let dir = tempdir().unwrap();
        let items = sample(dir.path());
        let req = ExportRequest {
            table_of_contents: true,
            running_head: true,
            author: "Ann Writer".into(),
            ..request(ExportFormat::Docx, items)
        };
        assert_eq!(
            req.running_head_text().as_deref(),
            Some("Writer / MY NOVEL")
        );
        let book = load_book(&req, dir.path()).unwrap();

        let docx = render_docx(&req, &book).unwrap();
        let document = unzip(&docx, "word/document.xml");
        assert!(
            document.contains("TOC \\o &quot;1-1&quot;") || document.contains("TOC \\o \"1-1\""),
            "{document}"
        );
        assert!(
            document.contains("titlePg"),
            "title page should have no header"
        );
        let headers: String = (1..=2)
            .map(|i| unzip(&docx, &format!("word/header{i}.xml")))
            .collect();
        assert!(
            headers.contains("Writer / MY NOVEL / ") && headers.contains("PAGE"),
            "{headers}"
        );

        let epub = render_epub(
            &ExportRequest {
                format: ExportFormat::Epub,
                ..req.clone()
            },
            &book,
        )
        .unwrap();
        assert!(unzip(&epub, "OEBPS/toc.xhtml").contains("Chapter 1"));

        let pdf = render_pdf(
            &ExportRequest {
                format: ExportFormat::Pdf,
                ..req
            },
            &book,
        )
        .unwrap();
        assert_eq!(&pdf[..4], b"%PDF");
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn front_and_back_matter() {
        let dir = tempdir().unwrap();
        let items = sample(dir.path());
        std::fs::write(
            dir.path().join("Thanks.md"),
            "---\nstatus: Done\n---\nThank you, {author}.",
        )
        .unwrap();
        let text = |kind, text: &str| MatterItem {
            kind,
            text: text.into(),
            name: None,
        };
        let req = ExportRequest {
            table_of_contents: true,
            front_matter: vec![
                text(MatterKind::Copyright, "Copyright © {year} {author}"),
                text(MatterKind::Dedication, "For *Sam*"),
                text(MatterKind::Epigraph, "   "),
            ],
            back_matter: vec![MatterItem {
                kind: MatterKind::Acknowledgments,
                text: String::new(),
                name: Some("Thanks.md".into()),
            }],
            ..request(ExportFormat::Markdown, items)
        };
        let book = load_book(&req, dir.path()).unwrap();
        assert_eq!(book.front.len(), 2, "empty pages are skipped");
        let year = chrono::Local::now().format("%Y").to_string();

        let md = compile_book_markdown(&req, &book);
        let copyright = md.find(&format!("Copyright © {year} A. Writer")).unwrap();
        let dedication = md.find("For *Sam*").unwrap();
        let chapter = md.find("## Chapter 1").unwrap();
        let thanks = md
            .find("## Acknowledgments\n\nThank you, A. Writer.")
            .unwrap();
        assert!(
            md.starts_with("# My Novel")
                && copyright < dedication
                && dedication < chapter
                && chapter < thanks,
            "{md}"
        );
        assert!(!md.contains("status:"));

        let html = render_html(&req, &book);
        assert!(
            html.contains("matter-dedication matter-centered page-break"),
            "{html}"
        );
        assert!(html.contains("<h2 class=\"matter-heading\">Acknowledgments</h2>"));

        let docx = render_docx(&req, &book).unwrap();
        let document = unzip(&docx, "word/document.xml");
        let (c, t, a) = (
            document.find("Copyright ©").unwrap(),
            document.find("TOC").unwrap(),
            document.find("Acknowledgments").unwrap(),
        );
        assert!(
            c < t && t < a,
            "front matter before contents, back matter at the end"
        );

        let epub = render_epub(&req, &book).unwrap();
        let nav = unzip(&epub, "OEBPS/toc.xhtml");
        assert!(
            nav.contains("Acknowledgments") && !nav.contains("copyright"),
            "{nav}"
        );
        assert!(unzip(&epub, "OEBPS/front_02_dedication.xhtml").contains("Sam"));

        let pdf = render_pdf(&req, &book).unwrap();
        assert_eq!(&pdf[..4], b"%PDF");
    }

    #[test]
    fn compile_settings_round_trip() {
        let dir = tempdir().unwrap();
        std::fs::create_dir(dir.path().join("Novel")).unwrap();
        assert_eq!(read_compile_settings(dir.path(), "Novel").unwrap(), None);
        let settings = serde_json::json!({ "version": 1, "excluded": ["Notes"] });
        write_compile_settings(dir.path(), "Novel", &settings).unwrap();
        let back: serde_json::Value =
            serde_json::from_str(&read_compile_settings(dir.path(), "Novel").unwrap().unwrap())
                .unwrap();
        assert_eq!(back, settings);
        assert!(write_compile_settings(dir.path(), "Missing", &settings).is_err());
        assert!(write_compile_settings(dir.path(), "../x", &settings).is_err());
        assert!(write_compile_settings(dir.path(), "Novel", &serde_json::json!([1])).is_err());
    }

    #[test]
    fn rejects_paths_outside_content() {
        let dir = tempdir().unwrap();
        let items = vec![ExportItem::Document {
            name: "../secret.md".into(),
            title: None,
        }];
        assert!(load_parts(dir.path(), &items).is_err());
    }
}
