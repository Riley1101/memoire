//! The manuscript as a Word document.

use docx_rs::{
    AlignmentType, BreakType, Docx, FieldCharType, Header, InstrPAGE, InstrText, LineSpacing,
    LineSpacingType, PageMargin, PageNumType, Paragraph, Run, RunFonts, SectionProperty,
    SpecialIndentType, Style, StyleType, TableOfContents, TableOfContentsItem,
};

use super::screenplay::{COLUMN_INCHES, Piece};
use super::*;
use editor_core::{Inline, InlineContent, MarkSet, ScriptElement};

#[derive(Clone, Copy, Default)]
pub(super) struct Marks {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

pub(super) struct DocxWriter {
    docx: Docx,
    manuscript: bool,
    chapter_page_breaks: bool,
    runs: Vec<Run>,
    marks: Marks,
    heading: Option<usize>,
    quote_depth: usize,
    lists: Vec<Option<u64>>,
    in_code_block: bool,
    in_script: bool,
    code_block: String,
    seen_top_heading: bool,
    matter: Option<MatterStyle>,
    picture: Option<(Picture, String)>,
}

pub(super) const COLUMN_TWIPS: u32 = 11906 - 2 * TWIPS_PER_INCH as u32;
pub(super) const EMU_PER_TWIP: u32 = 635;
pub(super) const EMU_PER_PIXEL: u32 = 9525;

pub(super) const TWIPS_PER_INCH: i32 = 1440;

impl DocxWriter {
    fn new(manuscript: bool, chapter_page_breaks: bool, book: &Book) -> Self {
        let screenplay = book.is_screenplay();
        let body_font = if screenplay {
            SCRIPT_FONT
        } else if manuscript {
            "Times New Roman"
        } else {
            "Georgia"
        };
        let fonts = RunFonts::new()
            .ascii(body_font)
            .hi_ansi(body_font)
            .cs(body_font)
            .east_asia(body_font);
        let mut docx = Docx::new()
            .default_fonts(fonts)
            .default_size(24)
            .page_margin(
                PageMargin::new()
                    .top(TWIPS_PER_INCH)
                    .bottom(TWIPS_PER_INCH)
                    .left(TWIPS_PER_INCH)
                    .right(TWIPS_PER_INCH),
            );

        let heading_sizes = [40usize, 32, 28, 26, 24, 24];
        for (i, size) in heading_sizes.iter().enumerate() {
            let level = i + 1;
            if screenplay {
                docx = docx.add_style(
                    Style::new(format!("Heading{level}"), StyleType::Paragraph)
                        .name(format!("Heading {level}"))
                        .size(24)
                        .underline("single")
                        .align(AlignmentType::Center)
                        .outline_lvl(i)
                        .line_spacing(script_spacing(2).after(240)),
                );
                continue;
            }
            let mut style = Style::new(format!("Heading{level}"), StyleType::Paragraph)
                .name(format!("Heading {level}"))
                .size(*size)
                .outline_lvl(i)
                .line_spacing(LineSpacing::new().before(360).after(240));
            if manuscript {
                style = style.align(AlignmentType::Center);
            } else {
                style = style.bold();
            }
            docx = docx.add_style(style);
        }

        if book.has_screenplay() {
            for element in ScriptElement::ALL {
                docx = docx.add_style(script_style(element));
            }
        }

        DocxWriter {
            docx,
            manuscript,
            chapter_page_breaks,
            runs: Vec::new(),
            marks: Marks::default(),
            heading: None,
            quote_depth: 0,
            lists: Vec::new(),
            in_code_block: false,
            in_script: false,
            code_block: String::new(),
            seen_top_heading: false,
            matter: None,
            picture: None,
        }
    }

    fn body_paragraph(&self) -> Paragraph {
        let mut p = Paragraph::new();
        if matches!(
            self.matter,
            Some(MatterStyle::Small | MatterStyle::Centered)
        ) {
            p = p.line_spacing(LineSpacing::new().after(160));
            if self.matter == Some(MatterStyle::Centered) {
                p = p.align(AlignmentType::Center);
            }
        } else if self.manuscript {
            p = p
                .line_spacing(LineSpacing::new().line(480).after(0))
                .indent(
                    None,
                    Some(SpecialIndentType::FirstLine(TWIPS_PER_INCH / 2)),
                    None,
                    None,
                );
        } else {
            p = p.line_spacing(LineSpacing::new().line(300).after(160));
        }
        p
    }

    fn text_run(&self, text: &str) -> Run {
        let mut run = Run::new().add_text(text);
        if self.marks.bold {
            run = run.bold();
        }
        if self.marks.italic {
            run = run.italic();
        }
        if self.marks.strike {
            run = run.strike();
        }
        if self.marks.code {
            run = run.fonts(RunFonts::new().ascii("Courier New").hi_ansi("Courier New"));
        }
        match self.matter {
            Some(MatterStyle::Small) => run = run.size(20),
            Some(MatterStyle::Centered) => run = run.italic(),
            _ => {}
        }
        run
    }

    fn flush_paragraph(&mut self) {
        if self.runs.is_empty() {
            return;
        }
        let runs = std::mem::take(&mut self.runs);
        let mut p = if let Some(level) = self.heading {
            let mut p = Paragraph::new()
                .style(&format!("Heading{level}"))
                .keep_next(true);
            if level == 1 && self.chapter_page_breaks {
                if self.seen_top_heading {
                    p = p.page_break_before(true);
                }
                self.seen_top_heading = true;
            }
            p
        } else {
            let mut p = self.body_paragraph();
            let list_depth = self.lists.len() as i32;
            let left = TWIPS_PER_INCH / 2 * (self.quote_depth as i32 + list_depth);
            if left > 0 {
                p = p.indent(Some(left), None, None, None);
            }
            if self.quote_depth > 0 {
                p = p.italic();
            }
            p
        };
        for run in runs {
            p = p.add_run(run);
        }
        self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
    }

    fn centered_line(&mut self, text: &str) {
        self.flush_paragraph();
        let p = Paragraph::new()
            .align(AlignmentType::Center)
            .line_spacing(LineSpacing::new().before(240).after(240))
            .add_run(Run::new().add_text(text));
        self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
    }

    fn page_break(&mut self) {
        self.flush_paragraph();
        let p = Paragraph::new().add_run(Run::new().add_break(BreakType::Page));
        self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
    }

    fn write_matter(&mut self, m: &Matter) {
        let style = m.kind.style();
        match style {
            MatterStyle::Headed(heading) => {
                let p = Paragraph::new()
                    .align(AlignmentType::Center)
                    .keep_next(true)
                    .line_spacing(LineSpacing::new().before(TWIPS_PER_INCH as u32).after(480))
                    .add_run(Run::new().add_text(heading).size(40));
                self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
            }
            MatterStyle::Centered => {
                let p = Paragraph::new()
                    .line_spacing(LineSpacing::new().before(TWIPS_PER_INCH as u32 * 2));
                self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
            }
            MatterStyle::Small => {}
        }
        self.matter = Some(style);
        self.write_markdown(&m.body());
        self.matter = None;
    }

    fn write_markdown(&mut self, markdown: &str) {
        for event in clean_events(markdown) {
            self.event(event);
        }
        self.flush_paragraph();
    }

    fn write_script(&mut self, fountain: &str) {
        let mut new_page = false;
        for piece in screenplay::read(fountain) {
            let turn = std::mem::take(&mut new_page);
            match piece {
                Piece::Line {
                    element,
                    content,
                    gap,
                } => self.script_line(element, &content, gap, turn),
                Piece::Speech { cue, rows, gap } => {
                    self.script_line(ScriptElement::Character, &cue, gap, turn);
                    for (element, content) in &rows {
                        self.script_line(*element, content, 0, false);
                    }
                }
                Piece::PageBreak => new_page = true,
            }
        }
    }

    fn script_line(
        &mut self,
        element: ScriptElement,
        content: &InlineContent,
        gap: u32,
        new_page: bool,
    ) {
        let keep = matches!(
            element,
            ScriptElement::SceneHeading | ScriptElement::Character | ScriptElement::Parenthetical
        );
        let mut p = Paragraph::new()
            .style(script_style_id(element))
            .keep_next(keep)
            .widow_control(true)
            .line_spacing(script_spacing(gap));
        if new_page {
            p = p.page_break_before(true);
        }
        for piece in content.pieces() {
            match piece {
                Inline::Text { text, marks, .. } => {
                    let mut run = Run::new().add_text(text);
                    if marks.contains(MarkSet::BOLD) {
                        run = run.bold();
                    }
                    if marks.contains(MarkSet::ITALIC) {
                        run = run.italic();
                    }
                    p = p.add_run(run);
                }
                Inline::HardBreak => {
                    p = p.add_run(Run::new().add_break(BreakType::TextWrapping));
                }
                Inline::Image(_) | Inline::Html(_) => {}
            }
        }
        self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
    }

    fn write_picture(&mut self, picture: &Picture, alt: &str) {
        let png = picture.read().and_then(|file| {
            let bytes = if file.format == image::ImageFormat::Png {
                file.bytes
            } else {
                let decoded = image::load_from_memory(&file.bytes).ok()?;
                let mut png = std::io::Cursor::new(Vec::new());
                decoded.write_to(&mut png, image::ImageFormat::Png).ok()?;
                png.into_inner()
            };
            Some((bytes, file.width, file.height))
        });
        let Some((bytes, width, height)) = png else {
            let run = self.text_run(alt);
            self.runs.push(run);
            return;
        };
        let column = COLUMN_TWIPS * EMU_PER_TWIP;
        let (w, h) = if picture.figure {
            let w = match picture.width {
                Some(percent) => column / 100 * u32::from(percent),
                None => width.saturating_mul(EMU_PER_PIXEL).min(column),
            };
            (
                w,
                (u64::from(w) * u64::from(height) / u64::from(width)) as u32,
            )
        } else {
            let h = 12 * 20 * EMU_PER_TWIP;
            (
                (u64::from(h) * u64::from(width) / u64::from(height)) as u32,
                h,
            )
        };
        let pic = docx_rs::Pic::new_with_dimensions(bytes, width, height).size(w, h);
        if !picture.figure {
            self.runs.push(Run::new().add_image(pic));
            return;
        }
        self.flush_paragraph();
        let p = Paragraph::new()
            .align(AlignmentType::Center)
            .keep_next(!alt.is_empty())
            .line_spacing(LineSpacing::new().before(240).after(if alt.is_empty() {
                240
            } else {
                80
            }))
            .add_run(Run::new().add_image(pic));
        self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
        if !alt.is_empty() {
            let p = Paragraph::new()
                .align(AlignmentType::Center)
                .line_spacing(LineSpacing::new().after(240))
                .add_run(Run::new().add_text(alt).italic().size(20));
            self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
        }
    }

    fn event(&mut self, event: Event<'_>) {
        if let Some((_, alt)) = &mut self.picture {
            match event {
                Event::End(TagEnd::Image) => {
                    let (picture, alt) = self.picture.take().expect("open");
                    self.write_picture(&picture, &alt);
                }
                Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                Event::SoftBreak | Event::HardBreak => alt.push(' '),
                _ => {}
            }
            return;
        }
        if let Event::Start(tag) = &event
            && let Some(picture) = Picture::from_tag(tag)
        {
            self.picture = Some((picture, String::new()));
            return;
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Paragraph => self.flush_paragraph(),
                Tag::Heading { level, .. } => {
                    self.flush_paragraph();
                    self.heading = Some(heading_number(level));
                }
                Tag::BlockQuote(_) => {
                    self.flush_paragraph();
                    self.quote_depth += 1;
                }
                Tag::CodeBlock(_) => {
                    self.flush_paragraph();
                    self.in_script = screenplay::is_fence(&tag);
                    self.in_code_block = true;
                    self.code_block.clear();
                }
                Tag::List(start) => {
                    self.flush_paragraph();
                    self.lists.push(start);
                }
                Tag::Item => {
                    self.flush_paragraph();
                    let marker = match self.lists.last_mut() {
                        Some(Some(n)) => {
                            let marker = format!("{n}. ");
                            *n += 1;
                            marker
                        }
                        _ => "• ".to_string(),
                    };
                    self.runs.push(Run::new().add_text(marker));
                }
                Tag::Emphasis => self.marks.italic = true,
                Tag::Strong => self.marks.bold = true,
                Tag::Strikethrough => self.marks.strike = true,
                Tag::TableRow | Tag::TableHead => self.flush_paragraph(),
                Tag::TableCell if !self.runs.is_empty() => {
                    self.runs.push(Run::new().add_tab());
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Paragraph | TagEnd::Item | TagEnd::TableRow | TagEnd::TableHead => {
                    self.flush_paragraph();
                }
                TagEnd::Heading(_) => {
                    self.flush_paragraph();
                    self.heading = None;
                }
                TagEnd::BlockQuote(_) => {
                    self.flush_paragraph();
                    self.quote_depth = self.quote_depth.saturating_sub(1);
                }
                TagEnd::CodeBlock => {
                    self.in_code_block = false;
                    let code = std::mem::take(&mut self.code_block);
                    if std::mem::take(&mut self.in_script) {
                        self.write_script(&code);
                        return;
                    }
                    for line in code.trim_end_matches('\n').lines() {
                        let p = Paragraph::new()
                            .line_spacing(LineSpacing::new().line(240).after(0))
                            .indent(Some(TWIPS_PER_INCH / 2), None, None, None)
                            .add_run(
                                Run::new()
                                    .add_text(line)
                                    .fonts(
                                        RunFonts::new().ascii("Courier New").hi_ansi("Courier New"),
                                    )
                                    .size(20),
                            );
                        self.docx = std::mem::take(&mut self.docx).add_paragraph(p);
                    }
                }
                TagEnd::List(_) => {
                    self.flush_paragraph();
                    self.lists.pop();
                }
                TagEnd::Emphasis => self.marks.italic = false,
                TagEnd::Strong => self.marks.bold = false,
                TagEnd::Strikethrough => self.marks.strike = false,
                _ => {}
            },
            Event::Text(text) => {
                if self.in_code_block {
                    self.code_block.push_str(&text);
                } else {
                    let run = self.text_run(&text);
                    self.runs.push(run);
                }
            }
            Event::Code(text) => {
                let saved = self.marks;
                self.marks.code = true;
                let run = self.text_run(&text);
                self.runs.push(run);
                self.marks = saved;
            }
            Event::Html(raw) | Event::InlineHtml(raw) => {
                if let Some(inner) = raw
                    .trim()
                    .strip_prefix("<p class=\"separator\">")
                    .and_then(|s| s.strip_suffix("</p>"))
                {
                    let text = inner
                        .replace("&amp;", "&")
                        .replace("&lt;", "<")
                        .replace("&gt;", ">")
                        .replace("&quot;", "\"");
                    self.centered_line(&text);
                }
            }
            Event::SoftBreak => self.runs.push(Run::new().add_text(" ")),
            Event::HardBreak => self
                .runs
                .push(Run::new().add_break(BreakType::TextWrapping)),
            Event::Rule => self.centered_line("* * *"),
            _ => {}
        }
    }
}

const SCRIPT_FONT: &str = "Courier New";

fn script_fonts() -> RunFonts {
    RunFonts::new()
        .ascii(SCRIPT_FONT)
        .hi_ansi(SCRIPT_FONT)
        .cs(SCRIPT_FONT)
}

fn script_spacing(gap: u32) -> LineSpacing {
    LineSpacing::new()
        .line_rule(LineSpacingType::Exact)
        .line(240)
        .before(gap * 240)
        .after(0)
}

fn script_style_id(element: ScriptElement) -> &'static str {
    match element {
        ScriptElement::SceneHeading => "SceneHeading",
        ScriptElement::Action => "Action",
        ScriptElement::Character => "Character",
        ScriptElement::Parenthetical => "Parenthetical",
        ScriptElement::Dialogue => "Dialogue",
        ScriptElement::Transition => "Transition",
        ScriptElement::Centered => "Centered",
    }
}

fn script_style(element: ScriptElement) -> Style {
    let twips = |inches: f32| (inches * TWIPS_PER_INCH as f32).round() as i32;
    let (left, right) = screenplay::indents(element);
    let hang = (element == ScriptElement::Parenthetical).then_some(144);
    let style = Style::new(script_style_id(element), StyleType::Paragraph)
        .name(element.label())
        .size(24)
        .fonts(script_fonts())
        .indent(
            Some(twips(left) + hang.unwrap_or(0)),
            hang.map(SpecialIndentType::Hanging),
            Some(twips(right)),
            None,
        )
        .line_spacing(script_spacing(0));
    match element {
        ScriptElement::Transition => style.align(AlignmentType::Right),
        ScriptElement::Centered => style.align(AlignmentType::Center),
        _ => style,
    }
}

fn script_page(size: PageSize) -> ((u32, u32), PageMargin) {
    let (width, height): (u32, u32) = match size {
        PageSize::A4 => (11906, 16838),
        PageSize::Letter => (12240, 15840),
    };
    let left = TWIPS_PER_INCH * 3 / 2;
    let column = (COLUMN_INCHES * TWIPS_PER_INCH as f32) as i32;
    let margin = PageMargin::new()
        .top(TWIPS_PER_INCH)
        .bottom(TWIPS_PER_INCH)
        .left(left)
        .right(width as i32 - left - column)
        .header(TWIPS_PER_INCH / 2)
        .footer(TWIPS_PER_INCH / 2);
    ((width, height), margin)
}

fn page_number(run: Run) -> Run {
    run.add_field_char(FieldCharType::Begin, false)
        .add_instr_text(InstrText::PAGE(InstrPAGE::new()))
        .add_field_char(FieldCharType::Separate, false)
        .add_text("1")
        .add_field_char(FieldCharType::End, false)
}

impl DocxWriter {
    fn script_opening(&mut self, request: &ExportRequest, front: &[Matter]) {
        let ((width, height), margin) = script_page(request.page_size);
        let centered = |text: &str, before: u32| {
            Paragraph::new()
                .align(AlignmentType::Center)
                .line_spacing(LineSpacing::new().before(before))
                .add_run(Run::new().add_text(text).fonts(script_fonts()))
        };
        let (title, author) = (request.title.trim(), request.author.trim());
        let mut docx = std::mem::take(&mut self.docx);
        if !title.is_empty() {
            docx = docx.add_paragraph(
                Paragraph::new()
                    .align(AlignmentType::Center)
                    .line_spacing(LineSpacing::new().before(TWIPS_PER_INCH as u32 * 5 / 2))
                    .add_run(
                        Run::new()
                            .add_text(title.to_uppercase())
                            .underline("single")
                            .fonts(script_fonts()),
                    ),
            );
            if !author.is_empty() {
                docx = docx
                    .add_paragraph(centered("Written by", 960))
                    .add_paragraph(centered(author, 240));
            }
        }
        self.docx = docx;
        for (i, m) in front.iter().enumerate() {
            if i > 0 || !title.is_empty() {
                self.page_break();
            }
            self.write_matter(m);
        }
        let mut docx = std::mem::take(&mut self.docx);
        if !title.is_empty() || !front.is_empty() {
            docx = docx.add_paragraph(
                Paragraph::new().section_property(
                    SectionProperty::new()
                        .page_size(docx_rs::PageSize::new().size(width, height))
                        .page_margin(margin.clone()),
                ),
            );
        }
        let number = page_number(Run::new().fonts(script_fonts())).add_text(".");
        self.docx = docx
            .page_size(width, height)
            .page_margin(margin)
            .page_num_type(PageNumType::new().start(1))
            .header(
                Header::new()
                    .add_paragraph(Paragraph::new().align(AlignmentType::Right).add_run(number)),
            )
            .first_header(Header::new());
    }
}

pub(super) fn heading_number(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

pub(super) fn render_docx(request: &ExportRequest, book: &Book) -> Result<Vec<u8>, ExportError> {
    let parts = &book.parts;
    let mut writer = DocxWriter::new(request.manuscript_format, request.chapter_page_breaks, book);

    let screenplay = book.is_screenplay();
    if screenplay {
        writer.script_opening(request, &book.front);
    }

    let title = request.title.trim();
    if !title.is_empty() && !screenplay {
        let mut p = Paragraph::new()
            .align(AlignmentType::Center)
            .line_spacing(
                LineSpacing::new()
                    .before(TWIPS_PER_INCH as u32 * 3)
                    .after(240),
            )
            .add_run(Run::new().add_text(title).size(48));
        if !writer.manuscript {
            p = p.bold();
        }
        writer.docx = std::mem::take(&mut writer.docx).add_paragraph(p);
        if !request.author.trim().is_empty() {
            let p = Paragraph::new()
                .align(AlignmentType::Center)
                .add_run(Run::new().add_text(request.author.trim()).italic());
            writer.docx = std::mem::take(&mut writer.docx).add_paragraph(p);
        }
        writer.page_break();
    }

    for m in book.front.iter().filter(|_| !screenplay) {
        writer.write_matter(m);
        writer.page_break();
    }

    let entries = toc_entries(parts);
    if request.table_of_contents && !entries.is_empty() {
        let depth = entries.iter().map(|(level, _)| *level).max().unwrap_or(1);
        let mut toc = TableOfContents::new()
            .heading_styles_range(1, depth)
            .alias("Table of contents")
            .dirty()
            .add_before_paragraph(
                Paragraph::new()
                    .align(AlignmentType::Center)
                    .line_spacing(LineSpacing::new().after(480))
                    .add_run(Run::new().add_text("Contents").size(32)),
            );
        for (level, text) in &entries {
            toc = toc.add_item(
                TableOfContentsItem::new()
                    .text(text)
                    .level(*level)
                    .page_ref(""),
            );
        }
        writer.docx = std::mem::take(&mut writer.docx).add_table_of_contents(toc);
        writer.page_break();
    }

    if let Some(head) = request.running_head_text() {
        let mut run = Run::new();
        if !head.is_empty() {
            run = run.add_text(format!("{head} / "));
        }
        let run = page_number(run);
        let header =
            Header::new().add_paragraph(Paragraph::new().align(AlignmentType::Right).add_run(run));
        writer.docx = std::mem::take(&mut writer.docx).header(header);
        if !title.is_empty() {
            writer.docx = std::mem::take(&mut writer.docx).first_header(Header::new());
        }
    }

    let body_request = ExportRequest {
        title: String::new(),
        author: String::new(),
        ..request.clone()
    };
    writer.write_markdown(&compile_markdown(&body_request, parts));
    for m in &book.back {
        writer.page_break();
        writer.write_matter(m);
    }

    let mut out = std::io::Cursor::new(Vec::new());
    writer
        .docx
        .build()
        .pack(&mut out)
        .map_err(|e| ExportError::Docx(e.to_string()))?;
    Ok(out.into_inner())
}
