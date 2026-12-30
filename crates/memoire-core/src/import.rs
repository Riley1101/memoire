//! Brings existing writing into the content directory: Word documents, PDFs,
//! Scrivener projects, RTF, and folders of Markdown (including Obsidian vaults).
//!
//! Imports only ever create new files and folders; nothing existing is
//! overwritten. The app orders writings by name, so when a source has its own
//! order (Scrivener's binder, a document's headings) and the names wouldn't
//! sort that way, the order is saved the way dragging saves it: `order` in a
//! writing's front matter, and the binder's list of parts for folders. Names
//! stay as they were in the source, since exports print them as titles
//! (`crate::titles`, which also drops a number or heading that only repeats
//! the title).

use crate::error::ImportError;
use crate::rtf::rtf_to_markdown;
use crate::titles::{file_stem as clean_name, tidy, to_save};
use quick_xml::events::{BytesStart, Event};
use quick_xml::{Reader, XmlVersion};
use serde::Serialize;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub created: Vec<String>,
    pub folders: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct Meta {
    pub synopsis: Option<String>,
    pub status: Option<String>,
    pub label: Option<String>,
    pub order: Option<String>,
    pub title: Option<String>,
}

impl Meta {
    fn is_empty(&self) -> bool {
        self.synopsis.is_none()
            && self.status.is_none()
            && self.label.is_none()
            && self.order.is_none()
            && self.title.is_none()
    }
}

pub fn with_front_matter(meta: &Meta, body: &str) -> String {
    if meta.is_empty() {
        return body.to_string();
    }
    let mut out = String::from("---\n");
    for (key, value) in [
        ("synopsis", &meta.synopsis),
        ("status", &meta.status),
        ("label", &meta.label),
        ("order", &meta.order),
        ("title", &meta.title),
    ] {
        if let Some(value) = value.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            out.push_str(&format!(
                "{key}: {}\n",
                serde_json::to_string(value).unwrap_or_default()
            ));
        }
    }
    out.push_str("---\n\n");
    out.push_str(body);
    out
}

fn unique_child(dir: &Path, base: &str, ext: &str) -> PathBuf {
    let existing: Vec<String> = crate::disk::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    let free = crate::library::first_free(base, |stem| {
        let candidate = format!("{stem}{ext}");
        existing
            .iter()
            .any(|name| name.eq_ignore_ascii_case(&candidate))
    });
    dir.join(format!("{free}{ext}"))
}

pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let na: String = std::iter::from_fn(|| a.next_if(char::is_ascii_digit)).collect();
                let nb: String = std::iter::from_fn(|| b.next_if(char::is_ascii_digit)).collect();
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a.next();
                b.next();
            }
        }
    }
}

fn sorts_by_name(names: &[String]) -> bool {
    names.windows(2).all(|pair| {
        natural_cmp(&format!("{}.md", pair[0]), &format!("{}.md", pair[1])) == Ordering::Less
    })
}

fn order_key(index: usize) -> String {
    crate::library::order_key((index + 1) * crate::library::ORDER_STEP)
}

fn relative(content_dir: &Path, path: &Path) -> String {
    path.strip_prefix(content_dir)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn title_for(file: &Path, title: &str) -> Option<String> {
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    to_save(&stem, title).map(str::to_string)
}

fn write_one(
    target: &Path,
    stem: &str,
    text: &str,
    content_dir: &Path,
    report: &mut ImportReport,
) -> Result<(), ImportError> {
    let (file, text) = match tidy(stem, text) {
        Some(tidied) => {
            let file = unique_child(target, &clean_name(&tidied.title), ".md");
            let mut text = tidied.text;
            if let Some(n) = tidied.number {
                let order = crate::library::order_key(n * crate::library::ORDER_STEP);
                text = crate::titles::with_value(&text, "order", &order);
            }
            if let Some(title) = title_for(&file, &tidied.title) {
                text = crate::titles::with_value(&text, "title", &title);
            }
            (file, text)
        }
        None => (unique_child(target, stem, ".md"), text.to_string()),
    };
    write_new(&file, &text)?;
    report.created.push(relative(content_dir, &file));
    Ok(())
}

fn write_new(path: &Path, content: &str) -> Result<(), ImportError> {
    if let Some(parent) = path.parent() {
        crate::disk::create_dir_all(parent).map_err(ImportError::io("create", &parent))?;
    }
    crate::disk::write(path, content).map_err(ImportError::io("write", &path))
}

#[derive(Debug, PartialEq)]
pub(crate) enum DocBlock {
    Title(String),
    Heading(u8, String),
    Body(String),
}

fn attr(e: &BytesStart, name: &[u8]) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref().as_bytes() == name)
        .and_then(|a| a.normalized_value(XmlVersion::Implicit1_0).ok())
        .map(std::borrow::Cow::into_owned)
}

fn toggle_on(e: &BytesStart) -> bool {
    !matches!(attr(e, b"val").as_deref(), Some("0" | "false" | "none"))
}

fn heading_from_style(style: &str) -> Option<u8> {
    let lower = style.to_lowercase();
    if lower == "title" {
        return Some(0);
    }
    let digits: String = lower.chars().filter(char::is_ascii_digit).collect();
    let looks_like_heading = ["heading", "berschrift", "titre", "titolo", "título", "kop"]
        .iter()
        .any(|word| lower.contains(word));
    if looks_like_heading {
        digits.parse::<u8>().ok().filter(|n| (1..=6).contains(n))
    } else {
        None
    }
}

fn parse_docx_blocks(document_xml: &str) -> Result<Vec<DocBlock>, ImportError> {
    let mut reader = Reader::from_str(document_xml);
    let mut blocks = Vec::new();

    let mut in_paragraph = false;
    let mut heading: Option<u8> = None;
    let mut list_item = false;
    let mut runs: Vec<(String, bool, bool)> = Vec::new();
    let mut bold = false;
    let mut italic = false;
    let mut in_run_props = false;
    let mut in_para_props = false;
    let mut in_text = false;
    let mut in_deleted = 0usize;
    let mut paragraph_depth = 0usize;
    let mut in_fallback = 0usize;

    loop {
        let event = reader
            .read_event()
            .map_err(|e| ImportError::Docx(e.to_string()))?;
        if in_fallback > 0 {
            match &event {
                Event::Start(e) if e.local_name().as_ref().as_bytes() == b"Fallback" => {
                    in_fallback += 1;
                }
                Event::End(e) if e.local_name().as_ref().as_bytes() == b"Fallback" => {
                    in_fallback -= 1;
                }
                Event::Eof => break,
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(ref e) | Event::Empty(ref e) => {
                let empty = matches!(event, Event::Empty(_));
                let outer = paragraph_depth <= 1;
                match e.local_name().as_ref().as_bytes() {
                    b"Fallback" if !empty => in_fallback = 1,
                    b"p" if !empty => {
                        if paragraph_depth == 0 {
                            in_paragraph = true;
                            heading = None;
                            list_item = false;
                            runs.clear();
                        } else if !runs.is_empty() {
                            runs.push((" ".into(), false, false));
                        }
                        paragraph_depth += 1;
                    }
                    b"pStyle" if outer => {
                        heading = attr(e, b"val")
                            .and_then(|s| heading_from_style(&s))
                            .or(heading);
                    }
                    b"outlineLvl" if outer => {
                        if let Some(level) = attr(e, b"val").and_then(|v| v.parse::<u8>().ok())
                            && level < 6
                        {
                            heading = Some(level + 1);
                        }
                    }
                    b"numPr" if outer => list_item = true,
                    b"r" if !empty => {
                        bold = false;
                        italic = false;
                    }
                    b"rPr" if !empty => in_run_props = true,
                    b"pPr" if !empty => in_para_props = true,
                    b"b" if in_run_props => bold = toggle_on(e),
                    b"i" if in_run_props => italic = toggle_on(e),
                    b"t" if !empty => in_text = true,
                    b"tab" if in_paragraph && !in_para_props => {
                        runs.push(("\t".into(), false, false));
                    }
                    b"br" | b"cr" if in_paragraph => runs.push(("\n".into(), false, false)),
                    b"del" if !empty => in_deleted += 1,
                    _ => {}
                }
            }
            Event::End(ref e) => match e.local_name().as_ref().as_bytes() {
                b"t" => in_text = false,
                b"rPr" => in_run_props = false,
                b"pPr" => in_para_props = false,
                b"del" => in_deleted = in_deleted.saturating_sub(1),
                b"p" if in_paragraph && paragraph_depth > 1 => {
                    paragraph_depth -= 1;
                    runs.push((" ".into(), false, false));
                }
                b"p" if in_paragraph => {
                    paragraph_depth = 0;
                    in_paragraph = false;
                    let text: String = runs.iter().map(|(t, _, _)| t.as_str()).collect();
                    if text.trim().is_empty() {
                        continue;
                    }
                    let plain = render_run(
                        text.split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ")
                            .as_str(),
                        false,
                        false,
                    );
                    match heading {
                        Some(0) => blocks.push(DocBlock::Title(plain)),
                        Some(level) => blocks.push(DocBlock::Heading(level, plain)),
                        None => {
                            let mut line = String::new();
                            for (text, bold, italic) in merge_runs(std::mem::take(&mut runs)) {
                                line.push_str(&render_run(&text, bold, italic));
                            }
                            let line = line
                                .split('\n')
                                .map(|part| {
                                    part.split(' ')
                                        .filter(|w| !w.is_empty())
                                        .collect::<Vec<_>>()
                                        .join(" ")
                                })
                                .collect::<Vec<_>>()
                                .join("  \n");
                            let line = line.trim();
                            blocks.push(DocBlock::Body(if list_item {
                                format!("- {line}")
                            } else {
                                line.to_string()
                            }));
                        }
                    }
                }
                _ => {}
            },
            Event::Text(ref t) if in_text && in_deleted == 0 => {
                let text = t.xml10_content();
                push_run(&mut runs, &text, bold, italic);
            }
            Event::GeneralRef(ref r) if in_text && in_deleted == 0 => {
                let name = r.xml10_content();
                if let Ok(text) = quick_xml::escape::unescape(&format!("&{name};")) {
                    push_run(&mut runs, &text, bold, italic);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(blocks)
}

fn push_run(runs: &mut Vec<(String, bool, bool)>, text: &str, bold: bool, italic: bool) {
    runs.push((text.to_string(), bold, italic));
}

pub(crate) fn merge_runs(runs: Vec<(String, bool, bool)>) -> Vec<(String, bool, bool)> {
    let mut merged: Vec<(String, bool, bool)> = Vec::new();
    for (text, bold, italic) in runs {
        match merged.last_mut() {
            Some(last) if last.1 == bold && last.2 == italic => last.0.push_str(&text),
            _ => merged.push((text, bold, italic)),
        }
    }
    merged
}

pub(crate) fn render_run(text: &str, bold: bool, italic: bool) -> String {
    let escaped: String = text
        .chars()
        .flat_map(|c| {
            let escape = matches!(c, '\\' | '*' | '_' | '[' | ']' | '`' | '<');
            escape.then_some('\\').into_iter().chain(std::iter::once(c))
        })
        .collect();
    if !bold && !italic {
        return escaped;
    }
    let core = escaped.trim();
    if core.is_empty() {
        return escaped;
    }
    let lead = &escaped[..escaped.len() - escaped.trim_start().len()];
    let trail = &escaped[escaped.trim_end().len()..];
    let marker = match (bold, italic) {
        (true, true) => "***",
        (true, false) => "**",
        _ => "*",
    };
    format!("{lead}{marker}{core}{marker}{trail}")
}

fn read_docx_blocks(path: &Path) -> Result<Vec<DocBlock>, ImportError> {
    let bytes = crate::disk::read(path).map_err(ImportError::io("open", &path))?;
    docx_blocks(std::io::Cursor::new(bytes), &path.display().to_string())
}

fn docx_blocks(file: impl Read + std::io::Seek, name: &str) -> Result<Vec<DocBlock>, ImportError> {
    let mut archive =
        zip::ZipArchive::new(file).map_err(|_| ImportError::NotWord(name.to_owned()))?;
    let mut xml = String::new();
    archive
        .by_name("word/document.xml")
        .map_err(|_| ImportError::NotWord(name.to_owned()))?
        .read_to_string(&mut xml)
        .map_err(ImportError::io("read", name))?;
    parse_docx_blocks(&xml)
}

fn blocks_to_markdown(blocks: &[DocBlock]) -> String {
    let mut out = Vec::new();
    for block in blocks {
        match block {
            DocBlock::Title(text) => out.push(format!("# {text}")),
            DocBlock::Heading(level, text) => {
                out.push(format!("{} {text}", "#".repeat(*level as usize)));
            }
            DocBlock::Body(text) => out.push(text.clone()),
        }
    }
    let mut joined = String::new();
    for (i, block) in out.iter().enumerate() {
        if i > 0 {
            let tight = block.starts_with("- ") && out[i - 1].starts_with("- ");
            joined.push_str(if tight { "\n" } else { "\n\n" });
        }
        joined.push_str(block);
    }
    joined.push('\n');
    joined
}

fn import_docx(
    path: &Path,
    target: &Path,
    content_dir: &Path,
    split: bool,
    report: &mut ImportReport,
) -> Result<(), ImportError> {
    write_blocks(
        &read_docx_blocks(path)?,
        path,
        target,
        content_dir,
        split,
        report,
    )
}

#[cfg(feature = "pdf")]
fn import_pdf(
    path: &Path,
    target: &Path,
    content_dir: &Path,
    split: bool,
    report: &mut ImportReport,
) -> Result<(), ImportError> {
    let bytes = crate::disk::read(path).map_err(ImportError::io("open", &path))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let pdf = crate::pdf_import::read_pdf(bytes, &name)?;
    write_blocks(&pdf.blocks, path, target, content_dir, split, report)?;
    report.warnings.extend(pdf.warnings);
    Ok(())
}

#[cfg(not(feature = "pdf"))]
fn import_pdf(
    path: &Path,
    _: &Path,
    _: &Path,
    _: bool,
    _: &mut ImportReport,
) -> Result<(), ImportError> {
    Err(ImportError::Unsupported(path.display().to_string()))
}

fn write_blocks(
    blocks: &[DocBlock],
    path: &Path,
    target: &Path,
    content_dir: &Path,
    split: bool,
    report: &mut ImportReport,
) -> Result<(), ImportError> {
    let stem = clean_name(&path.file_stem().unwrap_or_default().to_string_lossy());

    let top = blocks
        .iter()
        .filter_map(|b| match b {
            DocBlock::Heading(level, _) => Some(*level),
            _ => None,
        })
        .min();

    let Some(top) = top.filter(|_| split) else {
        return write_one(
            target,
            &stem,
            &blocks_to_markdown(blocks),
            content_dir,
            report,
        );
    };

    let mut sections: Vec<(String, Vec<&DocBlock>)> = Vec::new();
    for block in blocks {
        match block {
            DocBlock::Heading(level, text) if *level == top => {
                sections.push((crate::titles::plain(text), Vec::new()));
            }
            _ => {
                if sections.is_empty() {
                    sections.push(("Opening".to_string(), Vec::new()));
                }
                sections.last_mut().expect("just ensured").1.push(block);
            }
        }
    }

    let folder = unique_child(target, &stem, "");
    crate::disk::create_dir_all(&folder).map_err(ImportError::io("create", &folder))?;
    report.folders.push(relative(content_dir, &folder));
    let names: Vec<String> = sections.iter().map(|(n, _)| clean_name(n)).collect();
    let keep_order = !sorts_by_name(&names);
    for (i, ((title, members), name)) in sections.iter().zip(&names).enumerate() {
        let owned: Vec<DocBlock> = members
            .iter()
            .map(|b| match b {
                DocBlock::Heading(l, t) => {
                    DocBlock::Heading((*l).saturating_sub(top).max(1), t.clone())
                }
                DocBlock::Title(t) => DocBlock::Title(t.clone()),
                DocBlock::Body(t) => DocBlock::Body(t.clone()),
            })
            .collect();
        let file = unique_child(&folder, name, ".md");
        let meta = Meta {
            order: keep_order.then(|| order_key(i)),
            title: title_for(&file, title),
            ..Meta::default()
        };
        write_new(
            &file,
            &with_front_matter(&meta, &blocks_to_markdown(&owned)),
        )?;
        report.created.push(relative(content_dir, &file));
    }
    Ok(())
}

#[derive(Debug, Default)]
struct BinderItem {
    id: String,
    kind: String,
    title: String,
    status_id: Option<String>,
    label_id: Option<String>,
    include_in_compile: bool,
    children: Vec<BinderItem>,
}

#[derive(Debug, Default)]
struct ScrivenerProject {
    items: Vec<BinderItem>,
    statuses: HashMap<String, String>,
    labels: HashMap<String, String>,
}

fn parse_scrivx(xml: &str) -> Result<ScrivenerProject, ImportError> {
    let mut reader = Reader::from_str(xml);
    let mut project = ScrivenerProject::default();
    let mut stack: Vec<BinderItem> = Vec::new();
    let mut capture: Option<(Vec<u8>, Option<String>)> = None;
    let mut text = String::new();

    loop {
        match reader
            .read_event()
            .map_err(|e| ImportError::Scrivener(e.to_string()))?
        {
            Event::Start(e) => {
                let name = e.local_name().as_ref().as_bytes().to_vec();
                match name.as_slice() {
                    b"BinderItem" => stack.push(BinderItem {
                        id: attr(&e, b"UUID")
                            .or_else(|| attr(&e, b"ID"))
                            .unwrap_or_default(),
                        kind: attr(&e, b"Type").unwrap_or_default(),
                        include_in_compile: true,
                        ..Default::default()
                    }),
                    b"Title" | b"StatusID" | b"LabelID" | b"IncludeInCompile" => {
                        capture = Some((name, None));
                        text.clear();
                    }
                    b"Status" | b"Label" => {
                        capture = Some((name, attr(&e, b"ID")));
                        text.clear();
                    }
                    _ => {}
                }
            }
            Event::Text(t) => {
                if capture.is_some() {
                    text.push_str(&t.xml10_content());
                }
            }
            Event::GeneralRef(r) => {
                if capture.is_some() {
                    let name = r.xml10_content();
                    if let Ok(t) = quick_xml::escape::unescape(&format!("&{name};")) {
                        text.push_str(&t);
                    }
                }
            }
            Event::End(e) => {
                let name = e.local_name().as_ref().as_bytes().to_vec();
                if let Some((captured, id)) = capture.take_if(|(n, _)| *n == name) {
                    let value = text.trim().to_string();
                    match (captured.as_slice(), stack.last_mut()) {
                        (b"Title", Some(item)) => item.title = value,
                        (b"StatusID", Some(item)) => item.status_id = Some(value),
                        (b"LabelID", Some(item)) => item.label_id = Some(value),
                        (b"IncludeInCompile", Some(item)) => {
                            item.include_in_compile = value.eq_ignore_ascii_case("yes");
                        }
                        (b"Status", _) => {
                            if let Some(id) = id {
                                project.statuses.insert(id, value);
                            }
                        }
                        (b"Label", _) => {
                            if let Some(id) = id {
                                project.labels.insert(id, value);
                            }
                        }
                        _ => {}
                    }
                }
                if name == b"BinderItem"
                    && let Some(item) = stack.pop()
                {
                    match stack.last_mut() {
                        Some(parent) => parent.children.push(item),
                        None => project.items.push(item),
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(project)
}

fn scrivener_files(scriv: &Path, id: &str) -> (Option<PathBuf>, Option<PathBuf>) {
    let v3 = scriv.join("Files").join("Data").join(id);
    let v2 = scriv.join("Files").join("Docs");
    let content = [v3.join("content.rtf"), v2.join(format!("{id}.rtf"))]
        .into_iter()
        .find(|p| crate::disk::exists(p));
    let synopsis = [
        v3.join("synopsis.txt"),
        v2.join(format!("{id}_synopsis.txt")),
    ]
    .into_iter()
    .find(|p| crate::disk::exists(p));
    (content, synopsis)
}

struct ScrivenerImport<'a> {
    scriv: &'a Path,
    content_dir: &'a Path,
    project: &'a ScrivenerProject,
    skipped_media: usize,
    parts: Vec<String>,
}

impl ScrivenerImport<'_> {
    fn meta_for(&self, item: &BinderItem) -> Result<Meta, ImportError> {
        let (_, synopsis_path) = scrivener_files(self.scriv, &item.id);
        let synopsis = match synopsis_path {
            Some(p) => Some(crate::disk::read_to_string(&p).map_err(ImportError::io("read", &p))?),
            None => None,
        };
        let lookup = |id: &Option<String>, table: &HashMap<String, String>| {
            id.as_ref()
                .filter(|id| id.as_str() != "-1")
                .and_then(|id| table.get(id))
                .filter(|name| !matches!(name.as_str(), "No Status" | "No Label"))
                .cloned()
        };
        Ok(Meta {
            synopsis: synopsis
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            status: lookup(&item.status_id, &self.project.statuses),
            label: lookup(&item.label_id, &self.project.labels),
            order: None,
            title: None,
        })
    }

    fn write_items(
        &mut self,
        items: &[&BinderItem],
        dir: &Path,
        report: &mut ImportReport,
    ) -> Result<(), ImportError> {
        crate::disk::create_dir_all(dir).map_err(ImportError::io("create", dir))?;
        let titles: Vec<String> = items.iter().map(|i| clean_name(&i.title)).collect();
        let keep_order = !sorts_by_name(&titles);
        for (i, (item, name)) in items.iter().zip(&titles).enumerate() {
            let is_folder = item.kind.ends_with("Folder");
            let is_text = item.kind == "Text";
            if !is_folder && !is_text {
                self.skipped_media += 1;
                continue;
            }

            let (content_path, _) = scrivener_files(self.scriv, &item.id);
            let body = match content_path {
                Some(p) => {
                    let raw = crate::disk::read(&p).map_err(ImportError::io("read", &p))?;
                    rtf_to_markdown(&String::from_utf8_lossy(&raw))
                }
                None => String::new(),
            };
            let mut meta = self.meta_for(item)?;

            if is_text || !body.trim().is_empty() || !meta.is_empty() {
                meta.order = keep_order.then(|| order_key(i));
                let file = unique_child(dir, name, ".md");
                meta.title = title_for(&file, &item.title);
                let mut content = with_front_matter(&meta, &body);
                if !content.ends_with('\n') {
                    content.push('\n');
                }
                write_new(&file, &content)?;
                report.created.push(relative(self.content_dir, &file));
            }
            if is_folder || !item.children.is_empty() {
                let children: Vec<&BinderItem> = item.children.iter().collect();
                let sub = unique_child(dir, name, "");
                if keep_order {
                    self.parts.push(relative(self.content_dir, &sub));
                }
                self.write_items(&children, &sub, report)?;
            }
        }
        Ok(())
    }
}

fn import_scrivener(
    scriv: &Path,
    target: &Path,
    content_dir: &Path,
    report: &mut ImportReport,
) -> Result<(), ImportError> {
    let scrivx = crate::disk::read_dir(scriv)
        .map_err(ImportError::io("open", &scriv))?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("scrivx"))
        })
        .ok_or_else(|| ImportError::NoScrivx(scriv.to_owned()))?;
    let xml = crate::disk::read_to_string(&scrivx).map_err(ImportError::io("read", &scrivx))?;
    let project = parse_scrivx(&xml)?;

    let stem = clean_name(&scriv.file_stem().unwrap_or_default().to_string_lossy());
    let root = unique_child(target, &stem, "");
    report.folders.push(relative(content_dir, &root));

    let items: Vec<&BinderItem> = project
        .items
        .iter()
        .filter(|i| i.kind != "TrashFolder")
        .collect();
    let excluded = count_excluded(&project.items);
    let mut import = ScrivenerImport {
        scriv,
        content_dir,
        project: &project,
        skipped_media: 0,
        parts: Vec::new(),
    };
    import.write_items(&items, &root, report)?;
    add_to_part_order(content_dir, &import.parts)?;

    if import.skipped_media > 0 {
        report.warnings.push(format!(
            "{}: skipped {} PDFs, images or web pages (only text is imported).",
            stem, import.skipped_media
        ));
    }
    if excluded > 0 {
        report.warnings.push(format!(
            "{stem}: {excluded} items were marked “not included in compile” in Scrivener; they were imported anyway."
        ));
    }
    Ok(())
}

fn add_to_part_order(content_dir: &Path, folders: &[String]) -> Result<(), ImportError> {
    let Some(binder) = folders.first().and_then(|f| crate::name::binder(f)) else {
        return Ok(());
    };
    let mut parts = crate::library::part_order(content_dir, binder);
    for folder in folders {
        if let Some((_, part)) = folder.split_once('/')
            && !parts.iter().any(|p| p == part)
        {
            parts.push(part.to_string());
        }
    }
    crate::library::set_part_order(content_dir, binder, &parts)
        .map_err(|e| ImportError::Scrivener(e.to_string()))
}

fn count_excluded(items: &[BinderItem]) -> usize {
    items
        .iter()
        .filter(|i| i.kind != "TrashFolder")
        .map(|i| {
            usize::from(!i.include_in_compile && i.kind == "Text") + count_excluded(&i.children)
        })
        .sum()
}

const TEXT_EXTENSIONS: &[&str] = &["md", "markdown", "txt"];

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| list.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

fn convert_wikilinks(markdown: &str, lookup: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(markdown.len());
    let mut rest = markdown;
    while let Some(start) = rest.find("[[") {
        let Some(len) = rest[start + 2..].find("]]") else {
            break;
        };
        let inner = &rest[start + 2..start + 2 + len];
        if inner.contains('\n') || inner.contains("[[") {
            out.push_str(&rest[..start + 2]);
            rest = &rest[start + 2..];
            continue;
        }
        let embed = start > 0 && rest.as_bytes()[start - 1] == b'!';
        out.push_str(&rest[..if embed { start - 1 } else { start }]);

        let (target, alias) = match inner.split_once('|') {
            Some((t, a)) => (t, Some(a)),
            None => (inner, None),
        };
        let note = target.split('#').next().unwrap_or(target).trim();
        let text = alias.unwrap_or(target).trim();
        let key = crate::name::base(note).to_lowercase();
        match lookup.get(&key).filter(|_| !embed) {
            Some(name) => out.push_str(&format!(
                "[{}](#writing/{})",
                text.replace('[', "\\[").replace(']', "\\]"),
                crate::titles::encode_link(name)
            )),
            None => out.push_str(text),
        }
        rest = &rest[start + 2 + len + 2..];
    }
    out.push_str(rest);
    out
}

fn collect_text_files(
    dir: &Path,
    found: &mut Vec<PathBuf>,
    skipped: &mut usize,
) -> Result<(), ImportError> {
    let mut entries: Vec<PathBuf> = crate::disk::read_dir(dir)
        .map_err(ImportError::io("open", &dir))?
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        let hidden = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if crate::disk::is_dir(&path) {
            collect_text_files(&path, found, skipped)?;
        } else if has_extension(&path, TEXT_EXTENSIONS) {
            found.push(path);
        } else {
            *skipped += 1;
        }
    }
    Ok(())
}

type Note = (String, String, String);

fn import_markdown_folder(
    source: &Path,
    target: &Path,
    content_dir: &Path,
    report: &mut ImportReport,
) -> Result<(), ImportError> {
    let mut files = Vec::new();
    let mut skipped = 0;
    collect_text_files(source, &mut files, &mut skipped)?;
    let stem = clean_name(&source.file_name().unwrap_or_default().to_string_lossy());
    if files.is_empty() {
        report
            .warnings
            .push(format!("{stem}: no Markdown or text files found."));
        return Ok(());
    }

    let root = unique_child(target, &stem, "");
    report.folders.push(relative(content_dir, &root));

    let mut folders: Vec<(PathBuf, Vec<Note>)> = Vec::new();
    for file in &files {
        let rel = file.strip_prefix(source).unwrap_or(file);
        let mut dest_dir = root.clone();
        if let Some(parent) = rel.parent() {
            for part in parent.components() {
                dest_dir.push(clean_name(&part.as_os_str().to_string_lossy()));
            }
        }
        let raw = crate::disk::read(file).map_err(ImportError::io("read", file))?;
        let text = String::from_utf8_lossy(&raw).into_owned();
        let own = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let entry = (own.to_lowercase(), clean_name(&own), text);
        match folders.iter_mut().find(|(dir, _)| *dir == dest_dir) {
            Some((_, inside)) => inside.push(entry),
            None => folders.push((dest_dir, vec![entry])),
        }
    }

    let mut lookup: HashMap<String, String> = HashMap::new();
    let mut plan: Vec<(PathBuf, String)> = Vec::new();
    for (dir, mut inside) in folders {
        inside.sort_by(|a, b| {
            let order = |text: &str| crate::export::front_matter_value(text, "order");
            crate::library::compare_places(
                (order(&a.2).as_deref(), &format!("{}.md", a.1)),
                (order(&b.2).as_deref(), &format!("{}.md", b.1)),
            )
        });
        let (keys, named): (Vec<String>, Vec<(String, String)>) = inside
            .into_iter()
            .map(|(key, stem, text)| (key, (stem, text)))
            .unzip();
        for (key, settled) in keys.into_iter().zip(crate::titles::settle(&named)) {
            let dest = dir.join(format!("{}.md", settled.stem));
            lookup
                .entry(key)
                .or_insert_with(|| relative(content_dir, &dest));
            plan.push((dest, settled.text));
        }
    }

    for (dest, text) in plan {
        write_new(&dest, &convert_wikilinks(&text, &lookup))?;
        report.created.push(relative(content_dir, &dest));
    }
    if skipped > 0 {
        report.warnings.push(format!(
            "{stem}: skipped {skipped} files that aren't Markdown or text (images, PDFs…)."
        ));
    }
    Ok(())
}

fn import_single_text(
    path: &Path,
    target: &Path,
    content_dir: &Path,
    report: &mut ImportReport,
) -> Result<(), ImportError> {
    let raw = crate::disk::read(path).map_err(ImportError::io("read", &path))?;
    let body = text_to_markdown(path, &raw);
    let stem = clean_name(&path.file_stem().unwrap_or_default().to_string_lossy());
    write_one(target, &stem, &body, content_dir, report)
}

fn text_to_markdown(path: &Path, raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    if has_extension(path, &["rtf"]) {
        rtf_to_markdown(&text)
    } else {
        text.into_owned()
    }
}

fn project_of(source: &Path) -> &Path {
    match source.parent() {
        Some(project)
            if has_extension(source, &["scrivx"]) && has_extension(project, &["scriv"]) =>
        {
            project
        }
        _ => source,
    }
}

pub fn import_sources(
    sources: &[PathBuf],
    target_dir: &str,
    split_at_headings: bool,
    content_dir: &Path,
) -> Result<ImportReport, ImportError> {
    if Path::new(target_dir)
        .components()
        .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return Err(ImportError::InvalidDestination(target_dir.to_owned()));
    }
    let target = content_dir.join(target_dir);
    crate::disk::create_dir_all(&target).map_err(ImportError::io("create", &target))?;

    let mut report = ImportReport::default();
    for source in sources {
        let source = project_of(source);
        if content_dir.starts_with(source) || source.starts_with(content_dir) {
            report.warnings.push(format!(
                "{} is inside your library already.",
                source.display()
            ));
            continue;
        }
        let result = if crate::disk::is_dir(source) && has_extension(source, &["scriv"]) {
            import_scrivener(source, &target, content_dir, &mut report)
        } else if crate::disk::is_dir(source) {
            import_markdown_folder(source, &target, content_dir, &mut report)
        } else if has_extension(source, &["docx"]) {
            import_docx(source, &target, content_dir, split_at_headings, &mut report)
        } else if has_extension(source, &["pdf"]) {
            import_pdf(source, &target, content_dir, split_at_headings, &mut report)
        } else if has_extension(source, &["md", "markdown", "txt", "rtf"]) {
            import_single_text(source, &target, content_dir, &mut report)
        } else {
            Err(ImportError::Unsupported(source.display().to_string()))
        };
        if let Err(e) = result {
            report.warnings.push(e.to_string());
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    #[test]
    fn natural_order() {
        assert_eq!(natural_cmp("Chapter 2", "chapter 10"), Ordering::Less);
        assert!(sorts_by_name(&["Arrival".into(), "Departure".into()]));
        assert!(!sorts_by_name(&["Opening".into(), "Arrival".into()]));
    }

    #[test]
    fn front_matter_quotes_values() {
        let meta = Meta {
            synopsis: Some("She says: \"no\"\nThen leaves.".into()),
            status: Some("First Draft".into()),
            label: None,
            order: None,
            title: None,
        };
        let out = with_front_matter(&meta, "Body");
        assert_eq!(
            out,
            "---\nsynopsis: \"She says: \\\"no\\\"\\nThen leaves.\"\nstatus: \"First Draft\"\n---\n\nBody"
        );
        assert_eq!(with_front_matter(&Meta::default(), "Body"), "Body");
    }

    #[test]
    fn docx_headings_emphasis_lists_and_entities() {
        let xml = r#"<w:document xmlns:w="x"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Chapter One</w:t></w:r></w:p>
            <w:p><w:r><w:t xml:space="preserve">It was </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>dark</w:t></w:r><w:r><w:t xml:space="preserve"> &amp; cold.</w:t></w:r></w:p>
            <w:p><w:r><w:rPr><w:i/><w:b w:val="0"/></w:rPr><w:t>quiet</w:t></w:r><w:del><w:r><w:delText>gone</w:delText></w:r></w:del></w:p>
            <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/></w:numPr></w:pPr><w:r><w:t>one</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t>two</w:t></w:r></w:p>
            <w:p/>
        </w:body></w:document>"#;
        let blocks = parse_docx_blocks(xml).unwrap();
        assert_eq!(blocks[0], DocBlock::Heading(1, "Chapter One".into()));
        assert_eq!(blocks[1], DocBlock::Body("It was **dark** & cold.".into()));
        assert_eq!(blocks[2], DocBlock::Body("*quiet*".into()));
        assert_eq!(blocks_to_markdown(&blocks[3..]), "- one\n- two\n");
    }

    #[test]
    fn docx_text_boxes_fallbacks_and_title() {
        let xml = r#"<w:document xmlns:w="x" xmlns:mc="m"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>My *Book*</w:t></w:r></w:p>
            <w:p><w:r><w:t xml:space="preserve">Before </w:t></w:r><w:r><mc:AlternateContent>
                <mc:Choice><w:drawing><w:txbxContent><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>boxed</w:t></w:r></w:p></w:txbxContent></w:drawing></mc:Choice>
                <mc:Fallback><w:pict><w:txbxContent><w:p><w:r><w:t>boxed</w:t></w:r></w:p></w:txbxContent></w:pict></mc:Fallback>
            </mc:AlternateContent></w:r><w:r><w:t xml:space="preserve"> after.</w:t></w:r></w:p>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>One</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let blocks = parse_docx_blocks(xml).unwrap();
        assert_eq!(blocks[0], DocBlock::Title("My \\*Book\\*".into()));
        assert_eq!(blocks[1], DocBlock::Body("Before boxed after.".into()));
        assert_eq!(blocks[2], DocBlock::Heading(1, "One".into()));
        assert_eq!(blocks.len(), 3);
    }

    fn write_docx(path: &Path, document_xml: &str) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file(
            "word/document.xml",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(document_xml.as_bytes()).unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn docx_split_into_ordered_writings() {
        let content = tempdir().unwrap();
        let sources = tempdir().unwrap();
        let docx = sources.path().join("My Book.docx");
        let heading = |t: &str| {
            format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>{t}</w:t></w:r></w:p>"#
            )
        };
        let para = |t: &str| format!(r"<w:p><w:r><w:t>{t}</w:t></w:r></w:p>");
        let xml = format!(
            r#"<w:document xmlns:w="x"><w:body>{}{}{}{}{}</w:body></w:document>"#,
            para("Dedication."),
            heading("Winter"),
            para("Cold."),
            heading("Autumn"),
            para("Leaves.")
        );
        write_docx(&docx, &xml);

        let report = import_sources(&[docx], "", true, content.path()).unwrap();
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(
            report.created,
            vec![
                "My Book/Opening.md",
                "My Book/Winter.md",
                "My Book/Autumn.md"
            ]
        );
        let winter = std::fs::read_to_string(content.path().join("My Book/Winter.md")).unwrap();
        assert_eq!(winter, "---\norder: \"0020\"\n---\n\nCold.\n");
    }

    #[cfg(feature = "pdf")]
    #[test]
    fn a_damaged_pdf_makes_nothing_and_says_so() {
        let content = tempdir().unwrap();
        let sources = tempdir().unwrap();
        let pdf = sources.path().join("Book.PDF");
        std::fs::write(&pdf, "nothing").unwrap();
        let report = import_sources(&[pdf], "", true, content.path()).unwrap();
        assert!(report.created.is_empty() && report.folders.is_empty());
        assert_eq!(report.warnings.len(), 1);
        assert!(report.warnings[0].starts_with("Book.PDF"));
    }

    #[test]
    fn scrivener_project_with_metadata() {
        let content = tempdir().unwrap();
        let sources = tempdir().unwrap();
        let scriv = sources.path().join("Novel.scriv");
        let data = scriv.join("Files/Data");
        let scene_a = "AAAA-1";
        let scene_b = "BBBB-2";
        for (id, rtf) in [
            (scene_a, r"{\rtf1 The {\i end} of it.\par}"),
            (scene_b, r"{\rtf1 Before it all.\par}"),
        ] {
            std::fs::create_dir_all(data.join(id)).unwrap();
            std::fs::write(data.join(id).join("content.rtf"), rtf).unwrap();
        }
        std::fs::write(data.join(scene_a).join("synopsis.txt"), "Everything ends.").unwrap();
        std::fs::write(
            scriv.join("Novel.scrivx"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<ScrivenerProject>
  <Binder>
    <BinderItem UUID="D" Type="DraftFolder"><Title>Draft</Title><Children>
      <BinderItem UUID="C1" Type="Folder"><Title>Chapter 1</Title><Children>
        <BinderItem UUID="{scene_a}" Type="Text"><Title>Zebra &amp; End</Title><MetaData><StatusID>2</StatusID><LabelID>-1</LabelID></MetaData></BinderItem>
        <BinderItem UUID="{scene_b}" Type="Text"><Title>Aardvark</Title></BinderItem>
      </Children></BinderItem>
    </Children></BinderItem>
    <BinderItem UUID="R" Type="ResearchFolder"><Title>Research</Title><Children>
      <BinderItem UUID="P" Type="PDF"><Title>Map</Title></BinderItem>
    </Children></BinderItem>
    <BinderItem UUID="T" Type="TrashFolder"><Title>Trash</Title></BinderItem>
  </Binder>
  <StatusSettings><StatusItems><Status ID="2">First Draft</Status></StatusItems></StatusSettings>
</ScrivenerProject>"#
            ),
        )
        .unwrap();

        let report =
            import_sources(std::slice::from_ref(&scriv), "", false, content.path()).unwrap();
        assert_eq!(
            report.created,
            vec![
                "Novel/Draft/Chapter 1/Zebra & End.md",
                "Novel/Draft/Chapter 1/Aardvark.md"
            ]
        );
        assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
        let zebra =
            std::fs::read_to_string(content.path().join("Novel/Draft/Chapter 1/Zebra & End.md"))
                .unwrap();
        assert_eq!(
            zebra,
            "---\nsynopsis: \"Everything ends.\"\nstatus: \"First Draft\"\norder: \"0010\"\n---\n\nThe *end* of it.\n"
        );
        assert!(content.path().join("Novel/Research").is_dir());
        assert!(!content.path().join("Novel/Trash").exists());

        let report =
            import_sources(&[scriv.join("Novel.scrivx")], "", false, content.path()).unwrap();
        assert_eq!(report.folders, vec!["Novel 2"]);
        assert_eq!(report.created.len(), 2);
    }

    #[test]
    fn scrivener_folders_keep_their_order_without_numbers() {
        let content = tempdir().unwrap();
        let sources = tempdir().unwrap();
        let scriv = sources.path().join("Novel.scriv");
        std::fs::create_dir_all(&scriv).unwrap();
        std::fs::write(
            scriv.join("Novel.scrivx"),
            r#"<ScrivenerProject><Binder>
                <BinderItem UUID="1" Type="Folder"><Title>Winter</Title></BinderItem>
                <BinderItem UUID="2" Type="Folder"><Title>Autumn</Title></BinderItem>
            </Binder></ScrivenerProject>"#,
        )
        .unwrap();
        std::fs::create_dir_all(content.path().join("Shelf/Old")).unwrap();
        crate::library::set_part_order(content.path(), "Shelf", &["Old".into()]).unwrap();

        import_sources(std::slice::from_ref(&scriv), "", false, content.path()).unwrap();
        assert_eq!(
            crate::library::part_order(content.path(), "Novel"),
            ["Winter", "Autumn"]
        );
        import_sources(&[scriv], "Shelf", false, content.path()).unwrap();
        assert_eq!(
            crate::library::part_order(content.path(), "Shelf"),
            ["Old", "Novel/Winter", "Novel/Autumn"]
        );
    }

    #[test]
    fn obsidian_vault_links_and_hidden_folders() {
        let content = tempdir().unwrap();
        let sources = tempdir().unwrap();
        let vault = sources.path().join("Vault");
        std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
        std::fs::create_dir_all(vault.join("People")).unwrap();
        std::fs::write(vault.join(".obsidian/app.json"), "{}").unwrap();
        std::fs::write(vault.join("People/Ann (Lead).md"), "Ann.").unwrap();
        std::fs::write(
            vault.join("Plot.md"),
            "See [[Ann (Lead)|Ann]], [[Missing]] and ![[map.png]].",
        )
        .unwrap();
        std::fs::write(vault.join("map.png"), [0u8; 4]).unwrap();

        let report = import_sources(&[vault], "Imports", false, content.path()).unwrap();
        assert_eq!(report.created.len(), 2);
        let plot = std::fs::read_to_string(content.path().join("Imports/Vault/Plot.md")).unwrap();
        assert_eq!(
            plot,
            "See [Ann](#writing/Imports%2FVault%2FPeople%2FAnn%20%28Lead%29.md), Missing and map.png."
        );
        assert_eq!(report.warnings.len(), 1);
        assert!(!content.path().join("Imports/Vault/.obsidian").exists());
    }

    #[test]
    fn a_folder_that_numbers_its_files_and_repeats_the_title() {
        let content = tempdir().unwrap();
        let sources = tempdir().unwrap();
        let book = sources.path().join("Book");
        let part = book.join("Part One");
        std::fs::create_dir_all(&part).unwrap();
        std::fs::write(
            part.join("01 The Boast.md"),
            "# The Boast\n\nSee [[02 Terms]].",
        )
        .unwrap();
        std::fs::write(part.join("02 Terms.md"), "# Terms\n\nBy noon.").unwrap();
        std::fs::write(part.join("03 Who.md"), "# Who?\n\nHm.").unwrap();

        let report = import_sources(&[book], "", true, content.path()).unwrap();
        assert_eq!(
            report.created,
            [
                "Book/Part One/The Boast.md",
                "Book/Part One/Terms.md",
                "Book/Part One/Who.md"
            ]
        );
        let read = |name: &str| std::fs::read_to_string(content.path().join(name)).unwrap();
        assert_eq!(
            read("Book/Part One/The Boast.md"),
            "---\norder: \"0010\"\n---\n\nSee [02 Terms](#writing/Book%2FPart%20One%2FTerms.md)."
        );
        assert_eq!(
            read("Book/Part One/Who.md"),
            "---\ntitle: \"Who?\"\norder: \"0030\"\n---\n\nHm."
        );
    }

    #[test]
    fn never_overwrites_and_rejects_bad_targets() {
        let content = tempdir().unwrap();
        let sources = tempdir().unwrap();
        let note = sources.path().join("Note.md");
        std::fs::write(&note, "new").unwrap();
        std::fs::write(content.path().join("Note.md"), "old").unwrap();
        let report =
            import_sources(std::slice::from_ref(&note), "", false, content.path()).unwrap();
        assert_eq!(report.created, vec!["Note 2.md"]);
        assert_eq!(
            std::fs::read_to_string(content.path().join("Note.md")).unwrap(),
            "old"
        );
        assert!(import_sources(&[note], "../outside", false, content.path()).is_err());
    }
}
