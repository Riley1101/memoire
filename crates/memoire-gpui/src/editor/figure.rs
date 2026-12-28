//! Pictures in the writing: a figure (an image on a line of its own) drawn
//! as the picture, the menu a selected one brings up, and adding pictures by
//! paste, drop or the file picker.
//!
//! A figure is a paragraph holding one image (`Block::figure`). Its caret
//! goes either side of the picture, drawn as a tall bar beside it; clicking
//! the picture selects it. The picture is copied into the binder's `Images`
//! folder (`memoire_core::images`) and linked relatively, so the writing
//! stays plain Markdown.
//!
//! A picture on the web is fetched once a run, when its figure first shows,
//! and kept in memory for every writing that shows it.
//!
//! An image amid text stays a placeholder: GPUI's shaped text can't hold one.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use editor_core::{Block, BlockId, EditorCommand, ImageNode, Position};
use gpui::{
    AnyElement, Bounds, Context, ElementInputHandler, Entity, Focusable, ImageSource, IntoElement,
    ObjectFit, ParentElement, PathPromptOptions, Pixels, SharedString, Styled, StyledImage,
    Subscription, Window, canvas, div, fill, img, point, prelude::*, px, size,
};

use super::{EditorView, Frame, centre_in, reveal_in, select};
use crate::icons::{IconName, icon};
use crate::toast::{self, Toast};
use crate::ui::field::{FieldEvent, TextField};
use crate::ui::text_layout::Placed;

#[derive(Clone)]
pub(super) enum Laid {
    Text(Placed),
    Figure(Bounds<Pixels>),
}

impl Laid {
    pub(super) fn bounds(&self) -> Bounds<Pixels> {
        match self {
            Laid::Text(layout) => layout.bounds(),
            Laid::Figure(bounds) => *bounds,
        }
    }
}

pub(super) type Sizes = RefCell<HashMap<PathBuf, (f32, f32)>>;

#[derive(Clone)]
enum Web {
    Loading,
    #[cfg_attr(not(feature = "desktop"), allow(dead_code))]
    Ready {
        image: Arc<gpui::Image>,
        size: (f32, f32),
    },
    Failed,
}

thread_local! {
    static WEB: RefCell<HashMap<String, Web>> = RefCell::default();
}

fn web_picture(address: &str) -> Option<Web> {
    WEB.with_borrow(|web| web.get(address).cloned())
}

#[cfg(feature = "desktop")]
fn ready(bytes: Vec<u8>, extension: &str) -> Option<Web> {
    let format = match extension {
        "png" => gpui::ImageFormat::Png,
        "jpg" => gpui::ImageFormat::Jpeg,
        "gif" => gpui::ImageFormat::Gif,
        "webp" => gpui::ImageFormat::Webp,
        _ => return None,
    };
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    Some(Web::Ready {
        image: Arc::new(gpui::Image::from_bytes(format, bytes)),
        size: (width as f32, height as f32),
    })
}

pub(super) struct AltForm {
    pub block: BlockId,
    pub field: Entity<TextField>,
    _subscriptions: Vec<Subscription>,
}

pub(super) struct Resize {
    block: BlockId,
    centre: Pixels,
    measure: f32,
    width: f32,
}

const MAX_HEIGHT: f32 = 0.7;

const MIN_WIDTH: u8 = 10;

pub(super) const SIZES: [(&str, Option<u8>); 4] = [
    ("Auto", None),
    ("Small", Some(33)),
    ("Medium", Some(50)),
    ("Full", Some(100)),
];

const CARET_GAP: f32 = 4.;

impl EditorView {
    pub(super) fn image_file(&self, source: &str) -> Option<PathBuf> {
        let dir = self.path.as_deref()?.parent()?;
        memoire_core::images::resolve(dir, source)
    }

    fn natural_size(&self, path: &Path) -> Option<(f32, f32)> {
        if let Some(size) = self.image_sizes.borrow().get(path) {
            return Some(*size);
        }
        let (width, height) = image::ImageReader::open(path)
            .ok()?
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()?;
        let size = (width as f32, height as f32);
        self.image_sizes
            .borrow_mut()
            .insert(path.to_path_buf(), size);
        Some(size)
    }

    fn fetch_picture(address: String, cx: &mut Context<Self>) {
        let started = WEB.with_borrow_mut(|web| {
            if web.contains_key(&address) {
                return false;
            }
            web.insert(address.clone(), Web::Loading);
            true
        });
        if !started {
            return;
        }
        #[cfg(feature = "desktop")]
        cx.spawn(async move |_, cx| {
            let fetched = crate::sync::on_runtime({
                let address = address.clone();
                async move { memoire_core::images::download(&address).await }
            })
            .await;
            let picture = fetched
                .ok()
                .and_then(|(bytes, extension)| ready(bytes, extension))
                .unwrap_or(Web::Failed);
            WEB.with_borrow_mut(|web| web.insert(address, picture));
            cx.update(gpui::App::refresh_windows);
        })
        .detach();
        #[cfg(not(feature = "desktop"))]
        {
            WEB.with_borrow_mut(|web| web.insert(address, Web::Failed));
            cx.notify();
        }
    }

    pub(super) fn selected_figure(&self) -> Option<BlockId> {
        let selection = self.editor.selection();
        let (anchor, head) = (selection.anchor, selection.head);
        let whole = anchor.block == head.block
            && anchor.offset.min(head.offset) == 0
            && anchor.offset.max(head.offset) == 1;
        let block = self.block(head.block)?;
        (whole && block.figure().is_some()).then_some(head.block)
    }

    pub(super) fn render_figure(
        &self,
        block: &Block,
        image: &ImageNode,
        frame: &Frame,
        em: f32,
    ) -> AnyElement {
        let prose = &frame.prose;
        let mut fetch = None;
        let shown: Result<(ImageSource, (f32, f32)), &str> =
            match memoire_core::images::web_address(&image.source) {
                Some(address) => match web_picture(address) {
                    Some(Web::Ready { image, size }) => Ok((image.into(), size)),
                    Some(Web::Failed) => Err("This picture couldn't be downloaded"),
                    Some(Web::Loading) => Err("Loading the picture…"),
                    None => {
                        fetch = Some(address.to_string());
                        Err("Loading the picture…")
                    }
                },
                None => match self.image_file(&image.source) {
                    Some(path) => match self.natural_size(&path) {
                        Some(size) => Ok((path.into(), size)),
                        None => Err("Picture not found"),
                    },
                    None => Err("This picture can't be shown"),
                },
            };
        let natural = shown.as_ref().ok().map(|(_, size)| *size);
        let chosen = self
            .resize
            .as_ref()
            .filter(|resize| resize.block == block.id)
            .map(|resize| resize.width)
            .or_else(|| {
                image
                    .width
                    .map(|percent| frame.measure * f32::from(percent) / 100.)
            });
        let (width, height) = match (natural, chosen) {
            (Some((w, h)), Some(chosen)) if w > 0. && h > 0. => (chosen, chosen * h / w),
            (Some((w, h)), None) if w > 0. && h > 0. => {
                fit(w, h, frame.measure, frame.viewport * MAX_HEIGHT)
            }
            _ => (chosen.unwrap_or(frame.measure), em * 7.),
        };
        let alt: SharedString = image.alt.clone().into();
        let card_colors = (prose.code_bg, prose.counter, prose.rule);
        let picture = match shown {
            Ok((source, _)) => img(source)
                .size_full()
                .object_fit(ObjectFit::Contain)
                .rounded(px(4.))
                .with_fallback(move || card("This picture can't be shown", card_colors))
                .into_any_element(),
            Err(why) => card(why, card_colors),
        };

        let id = block.id;
        let selected = frame.selected_in(id, 1);
        let whole = selected
            .as_ref()
            .is_some_and(|r| r.start == 0 && r.end == 1);
        let crossed = selected.is_some() && !whole;
        let has_caret = frame.head.block == id;
        let collapsed = frame.start.1 == frame.end.1;
        let caret_after = (has_caret && collapsed).then_some(frame.head.offset > 0);
        let layouts = self.layouts.clone();
        let entity = frame.entity.clone();
        let focus = self.focus.clone();
        let caret_on = frame.focused && frame.caret_shown;
        let reveal = frame.reveal_caret && has_caret;
        let typewriter = frame.lit.is_some();
        let list_state = self.list.clone();
        let (tint, ring, caret_color) = (prose.selection.opacity(0.3), frame.caret, frame.caret);
        let anchor = (has_caret && frame.popover).then(|| self.anchor.clone());
        let resizing = self.resize.as_ref().is_some_and(|r| r.block == id);
        let handles = (whole && !crossed) || resizing;
        let measure = frame.measure;
        let handle = |side: &'static str| {
            let entity = frame.entity.clone();
            div()
                .id(side)
                .absolute()
                .top(gpui::relative(0.5))
                .mt(px(-18.))
                .when(side == "resize-left", |h| h.left(px(-5.)))
                .when(side == "resize-right", |h| h.right(px(-5.)))
                .w(px(10.))
                .h(px(36.))
                .rounded(px(5.))
                .border_2()
                .border_color(gpui::white())
                .bg(frame.caret)
                .cursor(gpui::CursorStyle::ResizeLeftRight)
                .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    entity.update(cx, |view, cx| view.start_resize(id, measure, cx));
                })
        };
        let caption = if image.alt.is_empty() { 0. } else { em * 1.9 };
        let overlay = canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                layouts.borrow_mut().insert(id, Laid::Figure(bounds));
                if let Some(address) = fetch {
                    entity.update(cx, |_, cx| Self::fetch_picture(address, cx));
                }
                if whole || crossed {
                    window.paint_quad(fill(bounds, tint).corner_radii(px(4.)));
                }
                if whole {
                    window.paint_quad(
                        gpui::outline(bounds, ring, gpui::BorderStyle::Solid)
                            .corner_radii(px(4.))
                            .border_widths(px(2.)),
                    );
                }
                let caret = caret_after.map(|after| {
                    let x = if after {
                        bounds.right() + px(CARET_GAP)
                    } else {
                        bounds.left() - px(CARET_GAP + 1.5)
                    };
                    Bounds::new(point(x, bounds.top()), size(px(1.5), bounds.size.height))
                });
                if has_caret {
                    window.handle_input(
                        &focus,
                        ElementInputHandler::new(bounds, entity.clone()),
                        cx,
                    );
                }
                if let Some(caret) = caret
                    && caret_on
                {
                    window.paint_quad(fill(caret, caret_color));
                }
                let hung = Bounds::new(
                    bounds.origin,
                    size(bounds.size.width, bounds.size.height + px(caption)),
                );
                if let Some(anchor) = &anchor
                    && anchor.replace(Some(hung)) != Some(hung)
                {
                    entity.update(cx, |_, cx| cx.notify());
                }
                if reveal {
                    let target = caret.unwrap_or(bounds);
                    if typewriter {
                        centre_in(&list_state, target, window);
                    } else {
                        reveal_in(&list_state, target, window);
                    }
                    entity.update(cx, |view, _| view.reveal_caret = false);
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(width))
                    .h(px(height))
                    .max_w_full()
                    .child(picture)
                    .child(overlay)
                    .when(handles, |frame| {
                        frame
                            .child(handle("resize-left"))
                            .child(handle("resize-right"))
                    }),
            )
            .when(!image.alt.is_empty(), |figure| {
                figure.child(
                    div()
                        .mt(px(em * 0.6))
                        .max_w(px(width.max(em * 16.)))
                        .text_center()
                        .text_size(px(em * 0.85))
                        .line_height(px(em * 1.3))
                        .italic()
                        .text_color(prose.counter)
                        .child(alt),
                )
            })
            .into_any_element()
    }

    fn library_place(&self) -> Option<(PathBuf, String)> {
        let path = self.path.as_ref()?;
        let name = self.library_name.clone()?;
        let root = path.ancestors().nth(name.split('/').count())?;
        Some((root.to_path_buf(), name))
    }

    fn store_image(&self, bytes: &[u8], hint: &str, cx: &mut Context<Self>) -> Option<String> {
        let Some((root, name)) = self.library_place() else {
            toast::error(
                "Couldn't add the picture",
                "This writing isn't in your library.",
                cx,
            );
            return None;
        };
        match memoire_core::images::save(&root, &name, bytes, hint) {
            Ok(link) => Some(link),
            Err(error) => {
                toast::error("Couldn't add the picture", error, cx);
                None
            }
        }
    }

    fn insert_figures(&mut self, links: Vec<String>, cx: &mut Context<Self>) {
        let commands: Vec<EditorCommand> = links
            .into_iter()
            .map(|link| EditorCommand::InsertFigure(ImageNode::new(link)))
            .collect();
        if !commands.is_empty() {
            self.apply_all(commands, cx);
        }
    }

    pub(super) fn paste_image(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        if let Some(link) = self.store_image(bytes, "pasted", cx) {
            self.insert_figures(vec![link], cx);
        }
    }

    pub(super) fn add_image_files(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        let mut links = Vec::new();
        for path in paths {
            let hint = path.file_name().and_then(|n| n.to_str()).unwrap_or("image");
            match memoire_core::disk::read(path) {
                Ok(bytes) => links.extend(self.store_image(&bytes, hint, cx)),
                Err(error) => {
                    toast::error("Couldn't read that picture", format!("{hint}: {error}"), cx);
                }
            }
        }
        self.insert_figures(links, cx);
    }

    pub(super) fn drop_files(
        &mut self,
        paths: &gpui::ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(at) = self.position_at(window.mouse_position(), None) {
            self.collapse_to(at, cx);
        }
        window.focus(&self.focus, cx);
        self.add_image_files(paths.paths(), cx);
    }

    pub fn pick_images(&mut self, cx: &mut Context<Self>) {
        Self::choose_image(true, None, cx);
    }

    fn choose_image(multiple: bool, replace: Option<BlockId>, cx: &mut Context<Self>) {
        let chosen = crate::files::pick(
            PathPromptOptions {
                files: true,
                directories: false,
                multiple,
                prompt: Some("Add".into()),
            },
            cx,
        );
        cx.spawn(async move |editor, cx| {
            let paths = match chosen.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) => return,
                Ok(Err(error)) => {
                    let error = error.to_string();
                    cx.update(|cx| {
                        toast::error("Couldn't open the file picker", error, cx);
                    });
                    return;
                }
                Err(_) => return,
            };
            editor
                .update(cx, |editor, cx| match replace {
                    Some(block) => editor.replace_image(block, &paths, cx),
                    None => editor.add_image_files(&paths, cx),
                })
                .ok();
        })
        .detach();
    }

    fn start_resize(&mut self, block: BlockId, measure: f32, cx: &mut Context<Self>) {
        let Some(Laid::Figure(bounds)) = self.layouts.borrow().get(&block).cloned() else {
            return;
        };
        self.alt = None;
        self.resize = Some(Resize {
            block,
            centre: bounds.center().x,
            measure,
            width: f32::from(bounds.size.width),
        });
        cx.notify();
    }

    pub(super) fn resize_move(&mut self, event: &gpui::MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(gpui::MouseButton::Left) {
            return self.finish_resize(cx);
        }
        let Some(resize) = &mut self.resize else {
            return;
        };
        let narrowest = resize.measure * f32::from(MIN_WIDTH) / 100.;
        resize.width = (f32::from((event.position.x - resize.centre).abs()) * 2.)
            .clamp(narrowest, resize.measure);
        cx.notify();
    }

    pub(super) fn finish_resize(&mut self, cx: &mut Context<Self>) {
        let Some(resize) = self.resize.take() else {
            return;
        };
        let percent = (resize.width / resize.measure * 100.)
            .round()
            .clamp(f32::from(MIN_WIDTH), 100.) as u8;
        self.set_image_width(resize.block, Some(percent), cx);
        cx.notify();
    }

    pub(super) fn set_image_width(
        &mut self,
        block: BlockId,
        width: Option<u8>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut image) = self.figure_in(block) else {
            return;
        };
        if image.width == width {
            return;
        }
        image.width = width;
        self.apply(
            EditorCommand::SetImage {
                block,
                offset: 0,
                image,
            },
            cx,
        );
    }

    pub(super) fn figure_in(&self, block: BlockId) -> Option<ImageNode> {
        self.block(block)?.figure().cloned()
    }

    pub(super) fn ask_replace_image(block: BlockId, cx: &mut Context<Self>) {
        Self::choose_image(false, Some(block), cx);
    }

    fn replace_image(&mut self, block: BlockId, paths: &[PathBuf], cx: &mut Context<Self>) {
        let (Some(path), Some(mut image)) = (paths.first(), self.figure_in(block)) else {
            return;
        };
        let hint = path.file_name().and_then(|n| n.to_str()).unwrap_or("image");
        let bytes = match memoire_core::disk::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                toast::error("Couldn't read that picture", error, cx);
                return;
            }
        };
        let Some(link) = self.store_image(&bytes, hint, cx) else {
            return;
        };
        image.source = link;
        self.apply(
            EditorCommand::SetImage {
                block,
                offset: 0,
                image,
            },
            cx,
        );
    }

    pub(super) fn reveal_image(&mut self, block: BlockId, cx: &mut Context<Self>) {
        let Some(image) = self.figure_in(block) else {
            return;
        };
        if let Some(address) = memoire_core::images::web_address(&image.source) {
            return cx.open_url(address);
        }
        let file = self
            .image_file(&image.source)
            .filter(|file| memoire_core::disk::exists(file));
        match file {
            Some(file) => cx.reveal_path(&file),
            None => toast::show(Toast::error("That picture's file isn't there"), cx),
        }
    }

    pub(super) fn remove_image(&mut self, block: BlockId, cx: &mut Context<Self>) {
        self.apply_all(
            vec![
                select(block, 0, 1),
                EditorCommand::Delete(editor_core::Direction::Backward),
            ],
            cx,
        );
    }

    pub(super) fn edit_description(
        &mut self,
        block: BlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(image) = self.figure_in(block) else {
            return;
        };
        let field = cx.new(|cx| TextField::new("Describe the picture", cx));
        field.update(cx, |field, cx| field.set_text(&image.alt, cx));
        let subscriptions = vec![
            cx.subscribe_in(&field, window, |view, _, event, window, cx| match event {
                FieldEvent::Submit => view.apply_description(window, cx),
                FieldEvent::Cancel => {
                    view.alt = None;
                    window.focus(&view.focus, cx);
                    cx.notify();
                }
                _ => {}
            }),
            cx.on_blur(&field.focus_handle(cx), window, |view, window, cx| {
                let kept = view
                    .alt
                    .as_ref()
                    .is_some_and(|form| form.field.focus_handle(cx).is_focused(window));
                if !kept && view.alt.take().is_some() {
                    cx.notify();
                }
            }),
        ];
        field.focus_handle(cx).focus(window, cx);
        self.alt = Some(AltForm {
            block,
            field,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn apply_description(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.alt.take() else { return };
        window.focus(&self.focus, cx);
        let Some(mut image) = self.figure_in(form.block) else {
            return cx.notify();
        };
        let alt = form.field.read(cx).text().trim().to_string();
        if alt == image.alt {
            return cx.notify();
        }
        image.alt = alt;
        self.apply(
            EditorCommand::SetImage {
                block: form.block,
                offset: 0,
                image,
            },
            cx,
        );
        self.select(
            Position::new(form.block, 0),
            Position::new(form.block, 1),
            cx,
        );
    }
}

fn fit(width: f32, height: f32, max_width: f32, max_height: f32) -> (f32, f32) {
    let scale = (max_width / width).min(max_height / height).min(1.);
    (width * scale, height * scale)
}

fn card(
    message: impl Into<SharedString>,
    (ground, muted, rule): (gpui::Hsla, gpui::Hsla, gpui::Hsla),
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p(px(12.))
        .rounded(px(6.))
        .border_1()
        .border_color(rule)
        .bg(ground)
        .text_color(muted)
        .font_family(crate::theme::system_ui())
        .text_size(px(13.))
        .line_height(px(18.))
        .not_italic()
        .child(icon(IconName::ImageOff, 22., 1.6).text_color(muted))
        .child(message.into())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn pictures_shrink_to_fit_and_never_grow() {
        assert_eq!(fit(100., 50., 600., 400.), (100., 50.));
        assert_eq!(fit(1200., 600., 600., 400.), (600., 300.));
        assert_eq!(fit(400., 1600., 600., 400.), (100., 400.));
    }
}
