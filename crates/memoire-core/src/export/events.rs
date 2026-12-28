//! The Markdown events every format is rendered from, cleaned of what only
//! means something inside the app, and the pictures among them.

use super::*;

pub(super) fn markdown_options() -> Options {
    Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_FOOTNOTES
}

pub(super) fn clean_events(markdown: &str) -> Vec<Event<'_>> {
    let mut skip_link_end = Vec::new();
    let mut events = Vec::new();
    let mut image: Option<(usize, Option<CowStr>)> = None;
    for event in Parser::new_ext(markdown, markdown_options()) {
        match event {
            Event::Start(Tag::Link { ref dest_url, .. }) => {
                let internal = dest_url.starts_with(DOC_REF_PREFIX);
                skip_link_end.push(internal);
                if !internal {
                    events.push(event);
                }
            }
            Event::End(TagEnd::Link) => {
                if !skip_link_end.pop().unwrap_or(false) {
                    events.push(event);
                }
            }
            Event::Start(Tag::Image { ref dest_url, .. }) => {
                let path = Path::new(dest_url.as_ref());
                let file =
                    (path.is_absolute() && crate::disk::is_file(path)).then(|| dest_url.clone());
                image = Some((events.len(), file));
            }
            Event::End(TagEnd::Image) => {
                let (start, file) = image.take().unwrap_or((events.len(), None));
                let width = strip_image_width(&mut events, start);
                if let Some(file) = file {
                    let id = width.map(|w| w.to_string()).unwrap_or_default();
                    events.insert(
                        start,
                        Event::Start(Tag::Image {
                            link_type: pulldown_cmark::LinkType::Inline,
                            dest_url: file,
                            title: CowStr::from(""),
                            id: CowStr::from(id),
                        }),
                    );
                    events.push(Event::End(TagEnd::Image));
                }
            }
            Event::Html(ref raw) if editor_core::is_line_break(raw) => {}
            Event::InlineHtml(ref raw) if editor_core::is_line_break(raw) => {
                events.push(Event::HardBreak);
            }
            Event::Html(ref raw) | Event::InlineHtml(ref raw) => {
                if raw.trim_start().starts_with("<p class=\"separator\">") {
                    events.push(event);
                } else {
                    events.push(Event::Text(CowStr::from(raw.to_string())));
                }
            }
            other => events.push(other),
        }
    }
    mark_figures(&mut events);
    events
}

pub(super) fn mark_figures(events: &mut [Event<'_>]) {
    for i in 1..events.len() {
        if !matches!(events[i], Event::Start(Tag::Image { .. }))
            || !matches!(events[i - 1], Event::Start(Tag::Paragraph))
        {
            continue;
        }
        let Some(end) = events[i..]
            .iter()
            .position(|e| matches!(e, Event::End(TagEnd::Image)))
            .map(|n| i + n)
        else {
            continue;
        };
        if matches!(events.get(end + 1), Some(Event::End(TagEnd::Paragraph)))
            && let Event::Start(Tag::Image { title, .. }) = &mut events[i]
        {
            *title = CowStr::from("figure");
        }
    }
}

pub(crate) struct Picture {
    pub path: PathBuf,
    pub figure: bool,
    pub width: Option<u8>,
}

impl Picture {
    pub(crate) fn from_tag(tag: &Tag<'_>) -> Option<Picture> {
        let Tag::Image {
            dest_url,
            title,
            id,
            ..
        } = tag
        else {
            return None;
        };
        let path = Path::new(dest_url.as_ref());
        path.is_absolute().then(|| Picture {
            path: path.to_path_buf(),
            figure: title.as_ref() == "figure",
            width: id.parse().ok(),
        })
    }

    pub(crate) fn read(&self) -> Option<PictureFile> {
        let bytes = crate::disk::read(&self.path).ok()?;
        let reader = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()
            .ok()?;
        let format = reader.format().filter(|f| {
            matches!(
                f,
                image::ImageFormat::Png
                    | image::ImageFormat::Jpeg
                    | image::ImageFormat::Gif
                    | image::ImageFormat::WebP
            )
        })?;
        let (width, height) = reader.into_dimensions().ok()?;
        (width > 0 && height > 0).then_some(PictureFile {
            bytes,
            format,
            width,
            height,
        })
    }
}

pub(crate) struct PictureFile {
    pub bytes: Vec<u8>,
    pub format: image::ImageFormat,
    pub width: u32,
    pub height: u32,
}

impl PictureFile {
    pub(crate) fn extension(&self) -> &'static str {
        self.format.extensions_str()[0]
    }

    pub(super) fn mime(&self) -> &'static str {
        self.format.to_mime_type()
    }
}

pub(super) fn draw_pictures<'a>(
    events: Vec<Event<'a>>,
    mut draw: impl FnMut(&Picture, &PictureFile, &str) -> Event<'a>,
) -> Vec<Event<'a>> {
    let mut out = Vec::with_capacity(events.len());
    let mut open: Option<(Picture, String)> = None;
    for event in events {
        if let Some((_, alt)) = &mut open {
            match event {
                Event::End(TagEnd::Image) => {
                    let (picture, alt) = open.take().expect("open");
                    out.push(match picture.read() {
                        Some(file) => draw(&picture, &file, &alt),
                        None => Event::Text(CowStr::from(alt)),
                    });
                }
                Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                Event::SoftBreak | Event::HardBreak => alt.push(' '),
                _ => {}
            }
            continue;
        }
        match &event {
            Event::Start(tag) => match Picture::from_tag(tag) {
                Some(picture) => open = Some((picture, String::new())),
                None => out.push(event),
            },
            _ => out.push(event),
        }
    }
    out
}

pub(super) fn strip_image_width(events: &mut Vec<Event<'_>>, start: usize) -> Option<u8> {
    let run = events[start..]
        .iter()
        .rposition(|event| !matches!(event, Event::Text(_)))
        .map_or(start, |last| start + last + 1);
    let text: String = events[run..]
        .iter()
        .filter_map(|event| match event {
            Event::Text(text) => Some(text.as_ref()),
            _ => None,
        })
        .collect();
    let (alt, width) = editor_core::split_width(&text);
    if width.is_some() {
        let alt = alt.to_string();
        events.truncate(run);
        if !alt.is_empty() {
            events.push(Event::Text(CowStr::from(alt)));
        }
    }
    width
}

pub(super) type PictureSource<'s> = &'s mut dyn FnMut(&Picture, &PictureFile) -> String;
