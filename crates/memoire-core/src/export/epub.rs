//! The manuscript as an EPUB.

use epub_builder::{EpubBuilder, EpubContent, ZipLibrary};

use super::*;

pub(super) struct Chapter {
    title: String,
    markdown: String,
}

pub(super) fn epub_chapters(request: &ExportRequest, parts: &[Part]) -> Vec<Chapter> {
    let has_headings = parts.iter().any(|p| matches!(p, Part::Heading { .. }));
    let top_level = parts
        .iter()
        .filter_map(|p| match p {
            Part::Heading { level, .. } => Some(*level),
            _ => None,
        })
        .min()
        .unwrap_or(1);

    let mut chapters: Vec<(String, Vec<&Part>)> = Vec::new();
    for part in parts {
        let starts_chapter = match part {
            Part::Heading { level, .. } => *level == top_level,
            Part::Document { .. } => !has_headings || chapters.is_empty(),
        };
        if starts_chapter || chapters.is_empty() {
            let title = match part {
                Part::Heading { text, .. } => text.clone(),
                Part::Document { title, label, .. } => title
                    .clone()
                    .filter(|t| !t.trim().is_empty())
                    .or_else(|| Some(label.clone()).filter(|l| !l.trim().is_empty()))
                    .unwrap_or_else(|| format!("Chapter {}", chapters.len() + 1)),
            };
            chapters.push((title, Vec::new()));
        }
        chapters.last_mut().expect("just pushed").1.push(part);
    }

    chapters
        .into_iter()
        .map(|(title, members)| {
            let owned: Vec<Part> = members.into_iter().cloned().collect();
            let chapter_request = ExportRequest {
                title: String::new(),
                author: String::new(),
                ..request.clone()
            };
            Chapter {
                title,
                markdown: compile_markdown(&chapter_request, &owned),
            }
        })
        .collect()
}

pub(super) fn xhtml_page(title: &str, body: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE html>\n<html xmlns=\"http://www.w3.org/1999/xhtml\" xmlns:epub=\"http://www.idpf.org/2007/ops\">\n<head>\n<meta charset=\"utf-8\"/>\n<title>{}</title>\n<link rel=\"stylesheet\" type=\"text/css\" href=\"stylesheet.css\"/>\n</head>\n<body>\n{}</body>\n</html>\n",
        html_escape(title),
        body
    )
}

pub(super) fn render_epub(request: &ExportRequest, book: &Book) -> Result<Vec<u8>, ExportError> {
    let err = |e: epub_builder::Error| ExportError::Epub(e.to_string());
    let mut builder = EpubBuilder::new(ZipLibrary::new().map_err(err)?).map_err(err)?;
    builder.epub_version(epub_builder::EpubVersion::V30);
    let title = if request.title.trim().is_empty() {
        "Untitled"
    } else {
        request.title.trim()
    };
    builder.set_title(title);
    if !request.author.trim().is_empty() {
        builder.add_author(request.author.trim());
    }
    builder.set_generator("Memoire");
    builder.set_languages(vec![request.language().to_string()]);
    builder.stylesheet(book_css(book).as_bytes()).map_err(err)?;
    builder.set_toc_name("Contents");

    let mut title_page = format!("<h1 class=\"book-title\">{}</h1>\n", html_escape(title));
    if !request.author.trim().is_empty() {
        title_page.push_str(credit_html(book));
        title_page.push_str(&format!(
            "<p class=\"book-author\">{}</p>\n",
            html_escape(request.author.trim())
        ));
    }
    builder
        .add_content(
            EpubContent::new("title.xhtml", xhtml_page(title, &title_page).as_bytes())
                .title(title)
                .reftype(epub_builder::ReferenceType::TitlePage),
        )
        .map_err(err)?;
    let mut pictures: Vec<(PathBuf, String, &'static str, Vec<u8>)> = Vec::new();
    let mut source = |picture: &Picture, file: &PictureFile| -> String {
        let at = match pictures.iter().position(|(path, ..)| *path == picture.path) {
            Some(at) => at,
            None => {
                let name = format!("images/picture-{}.{}", pictures.len() + 1, file.extension());
                pictures.push((picture.path.clone(), name, file.mime(), file.bytes.clone()));
                pictures.len() - 1
            }
        };
        pictures[at].1.clone()
    };
    let add_matter = |builder: &mut EpubBuilder<ZipLibrary>,
                      source: PictureSource,
                      place: &str,
                      pages: &[Matter]| {
        for (i, m) in pages.iter().enumerate() {
            let title = match m.kind.style() {
                MatterStyle::Headed(h) => h,
                _ => "",
            };
            let page = xhtml_page(
                if title.is_empty() { m.kind.id() } else { title },
                &matter_html(m, source),
            );
            builder
                .add_content(
                    EpubContent::new(
                        format!("{place}_{:02}_{}.xhtml", i + 1, m.kind.id()),
                        page.as_bytes(),
                    )
                    .title(title)
                    .reftype(m.kind.epub_reftype()),
                )
                .map_err(err)?;
        }
        Ok::<_, ExportError>(())
    };
    add_matter(&mut builder, &mut source, "front", &book.front)?;
    if request.table_of_contents {
        builder.inline_toc();
    }

    for (i, chapter) in epub_chapters(request, &book.parts).iter().enumerate() {
        let body = markdown_to_html(&chapter.markdown, &mut source);
        let page = xhtml_page(&chapter.title, &body);
        builder
            .add_content(
                EpubContent::new(format!("chapter_{:03}.xhtml", i + 1), page.as_bytes())
                    .title(chapter.title.as_str())
                    .reftype(epub_builder::ReferenceType::Text),
            )
            .map_err(err)?;
    }
    add_matter(&mut builder, &mut source, "back", &book.back)?;
    for (_, name, mime, bytes) in pictures {
        builder
            .add_resource(name, std::io::Cursor::new(bytes), mime)
            .map_err(err)?;
    }

    let mut out = Vec::new();
    builder.generate(&mut out).map_err(err)?;
    Ok(out)
}
