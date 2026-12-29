//! Drawing the writing: the page, its blocks and the text runs in them.

use super::*;

impl EditorView {
    pub(super) fn render_format_choice(
        screenplay: bool,
        theme: &Theme,
        view: &Entity<EditorView>,
    ) -> AnyElement {
        let mut choice = segmented(theme);
        for (id, name, script) in [
            ("format-prose", "Writing", false),
            ("format-screenplay", "Screenplay", true),
        ] {
            let view = view.clone();
            choice = choice.child(
                seg_button(id, script == screenplay, theme)
                    .child(name)
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, _, cx| {
                        if script != screenplay {
                            view.update(cx, |_, cx| cx.emit(PickFormat(script)));
                        }
                    }),
            );
        }
        div()
            .flex()
            .justify_center()
            .pt(px(theme.rem()))
            .child(choice)
            .into_any_element()
    }

    pub(super) fn render_header(&self, theme: &Theme, viewport: Pixels) -> AnyElement {
        title_block(&self.name(), &self.byline, self.wide, theme)
            .when(self.focus_mode, |header| {
                header.pb(viewport * 0.4 - px(theme.layout().writer_editor_pt))
            })
            .into_any_element()
    }

    pub(super) fn render_footer(theme: &Theme, viewport: Pixels) -> AnyElement {
        let mut footer = div().flex().flex_col();
        if theme.flavour == Flavour::Paper {
            footer = footer.child(ornament(theme).mt(px(2.5 * theme.rem())));
        }
        footer
            .child(div().h(viewport * 0.5 + px(96.)))
            .into_any_element()
    }

    pub(super) fn render_placeholder(
        &self,
        block: &Block,
        frame: &Frame,
        theme: &Theme,
    ) -> AnyElement {
        let colors = theme.colors();
        let paper = theme.flavour == Flavour::Paper;
        let color = if paper {
            colors.writer_placeholder_color
        } else {
            colors.placeholder
        };
        let mut hint = div()
            .absolute()
            .top_0()
            .left_0()
            .text_size(px(frame.prose.size))
            .line_height(px(frame.prose.size * frame.prose.leading))
            .text_color(color)
            .child(PLACEHOLDER);
        if paper {
            hint = hint.italic();
        }
        div()
            .relative()
            .child(hint)
            .child(self.render_block(block, frame, Around::body(&frame.prose)))
            .into_any_element()
    }

    pub(super) fn render_block(&self, block: &Block, frame: &Frame, around: Around) -> AnyElement {
        let prose = &frame.prose;
        let em = around.size;
        match &block.kind {
            BlockKind::Paragraph { .. } => match block.figure() {
                Some(image) => self.render_figure(block, image, frame, em),
                None => self
                    .editable(block, frame, around.text(em * prose.leading))
                    .into_any_element(),
            },
            BlockKind::Heading { level, .. } => {
                let heading = prose.heading(*level);
                let size = em * heading.scale;
                let look = Look {
                    size,
                    line_height: size * heading.line_height,
                    family: heading.family,
                    weight: heading.weight,
                    color: heading.color,
                    italic: heading.italic,
                    centred: heading.centred && around.centred,
                    ..around.text(0.)
                };
                self.editable(block, frame, look).into_any_element()
            }
            BlockKind::CodeBlock { .. } => {
                let pre = em * prose::PRE_SCALE;
                let look = Look {
                    size: pre * prose.code_scale,
                    line_height: pre * prose::PRE_LEADING,
                    family: theme::MONO,
                    weight: FontWeight::NORMAL,
                    italic: false,
                    color: prose.pre_text,
                    code: true,
                    centred: false,
                };
                div()
                    .p(px(pre * prose::PRE_PAD))
                    .rounded(px(prose::PRE_RADIUS))
                    .border_1()
                    .border_color(prose.pre_border)
                    .bg(prose.pre_bg)
                    .child(self.editable(block, frame, look))
                    .into_any_element()
            }
            BlockKind::Quote { blocks } => {
                let quote = &prose.quote;
                let size = em * quote.scale;
                let inner = Around {
                    size,
                    color: quote.color,
                    italic: quote.italic,
                    weight: FontWeight::MEDIUM,
                    centred: around.centred,
                };
                let paper = prose.paper();
                let (top, bottom, body) = self.stack(blocks, frame, inner, Nest::Quote);
                let is_paragraph = |b: Option<&Block>| {
                    b.is_some_and(|b| matches!(b.kind, BlockKind::Paragraph { .. }))
                };
                let top = if paper && is_paragraph(blocks.first()) {
                    0.
                } else {
                    top
                };
                let bottom = if paper && is_paragraph(blocks.last()) {
                    0.
                } else {
                    bottom
                };
                let mut el = div()
                    .relative()
                    .py(px(size * quote.pad_y))
                    .pl(px(size * quote.pad_left))
                    .child(div().pt(px(top)).pb(px(bottom)).child(body));
                if let Some((width, color)) = quote.rule {
                    el = el.border_l(px(width)).border_color(color);
                }
                if let Some(bg) = quote.background {
                    el = el.bg(bg);
                }
                if paper {
                    let mark = size * 2.5;
                    el = el.child(
                        div()
                            .absolute()
                            .left(px(-0.6 * mark))
                            .top(px(0.3 * mark - mark / 2.))
                            .font_family(theme::DISPLAY)
                            .font_weight(FontWeight::NORMAL)
                            .not_italic()
                            .text_size(px(mark))
                            .line_height(px(mark))
                            .text_color(prose.ornament.opacity(0.7))
                            .child("\u{201C}"),
                    );
                }
                el.into_any_element()
            }
            BlockKind::List {
                ordered,
                start,
                items,
                ..
            } => {
                let inner = Around {
                    centred: false,
                    ..around
                };
                let first = start.unwrap_or(1);
                let mut column = div().flex().flex_col().pl(px(em * prose::LIST_INDENT));
                let mut previous: Option<f32> = None;
                for (index, item) in items.iter().enumerate() {
                    let (top, bottom, body) = self.stack(&item.blocks, frame, inner, Nest::Item);
                    let top = top.max(em * prose::ITEM_GAP);
                    let gap = previous.map_or(0., |p: f32| p.max(top));
                    previous = Some(bottom.max(em * prose::ITEM_GAP));
                    let line = em * prose.leading;
                    let marker = match item.checked {
                        Some(checked) => {
                            let (view, list) = (frame.entity.clone(), block.id);
                            checkbox(checked, em, prose)
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                    cx.stop_propagation();
                                    view.update(cx, |view, cx| view.tick(list, index, cx));
                                })
                                .into_any_element()
                        }
                        None if *ordered => div()
                            .text_color(prose.counter)
                            .font_weight(FontWeight::NORMAL)
                            .not_italic()
                            .child(format!("{}.", first + index as u64))
                            .into_any_element(),
                        None => div()
                            .mr(px(em * 0.5))
                            .mb(px(em * 0.2))
                            .size(px(em * 0.35))
                            .rounded_full()
                            .bg(prose.bullet)
                            .into_any_element(),
                    };
                    let marker = div()
                        .absolute()
                        .top_0()
                        .left(px(-em * prose::LIST_INDENT))
                        .w(px(em * prose::LIST_INDENT))
                        .h(px(line))
                        .pr(px(em * 0.25))
                        .flex()
                        .items_center()
                        .justify_end()
                        .text_size(px(em))
                        .line_height(px(line))
                        .child(marker);
                    column = column.child(
                        div()
                            .mt(px(gap))
                            .relative()
                            .pl(px(em * prose::ITEM_PAD))
                            .child(marker)
                            .child(body),
                    );
                }
                column.into_any_element()
            }
            BlockKind::ThematicBreak => div().h(px(1.)).bg(prose.rule).into_any_element(),
            BlockKind::Table { table } => {
                let size = em * 0.95;
                let columns = table.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
                let mut grid = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .border_1()
                    .border_color(prose.rule);
                for (index, row) in table.rows.iter().enumerate() {
                    let head = index == 0;
                    let inner = Around {
                        size,
                        weight: if head {
                            FontWeight::SEMIBOLD
                        } else {
                            around.weight
                        },
                        centred: false,
                        ..around
                    };
                    let mut line = div().flex().w_full();
                    if head {
                        line = line.bg(prose.code_bg).border_b_2().border_color(prose.rule);
                    } else if index + 1 < table.rows.len() {
                        line = line.border_b_1().border_color(prose.rule);
                    }
                    for column in 0..columns {
                        let mut cell = div()
                            .flex_1()
                            .min_w_0()
                            .px(px(size * 0.875))
                            .py(px(size * 0.6));
                        if column + 1 < columns {
                            cell = cell.border_r_1().border_color(prose.rule);
                        }
                        if let Some(content) = row.cells.get(column) {
                            let (_, _, body) =
                                self.stack(&content.blocks, frame, inner, Nest::Item);
                            cell = cell.child(body);
                        }
                        line = line.child(cell);
                    }
                    grid = grid.child(line);
                }
                grid.into_any_element()
            }
            BlockKind::Script { element, .. } => self.render_script(block, *element, frame, around),
            BlockKind::Html { html } if editor_core::is_line_break(html) => {
                div().h(px(em * prose.leading)).into_any_element()
            }
            BlockKind::Html { html } => {
                let size = em * prose::PRE_SCALE * prose.code_scale;
                div()
                    .font_family(theme::MONO)
                    .font_weight(FontWeight::NORMAL)
                    .not_italic()
                    .text_size(px(size))
                    .line_height(px(size * prose::PRE_LEADING))
                    .text_color(prose.counter)
                    .child(html.clone())
                    .into_any_element()
            }
            BlockKind::Image { image } => div()
                .text_color(prose.counter)
                .child(image.alt.clone())
                .into_any_element(),
        }
    }

    pub(super) fn render_script(
        &self,
        block: &Block,
        element: ScriptElement,
        frame: &Frame,
        around: Around,
    ) -> AnyElement {
        let em = around.size;
        let column = frame.measure.min(script::COLUMN_EMS * em);
        let inch = column / 6.;
        let aside = element == ScriptElement::Action
            && text::engine_text(block).is_some_and(|text| script::is_aside(&text));
        let look = Look {
            family: theme::COURIER,
            color: if aside {
                frame.prose.counter
            } else {
                around.color
            },
            ..around.text(em * script::LEADING)
        };
        let empty = block
            .content()
            .is_some_and(editor_core::InlineContent::is_empty);
        let caret_here = frame.focused && frame.head.block == block.id;
        let mut text = div()
            .relative()
            .min_w(px(em * 0.6))
            .max_w_full()
            .child(self.editable(block, frame, look));
        if empty && caret_here {
            text = text.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .whitespace_nowrap()
                    .font_family(theme::COURIER)
                    .text_size(px(em))
                    .line_height(px(em * script::LEADING))
                    .text_color(frame.prose.counter)
                    .child(script::hint(element)),
            );
        }
        let (left, width) = script::indent(element);
        let mut line = div().flex().w(px(column)).mx_auto();
        line = match element {
            ScriptElement::Transition => line.justify_end().child(text),
            ScriptElement::Centered => line.justify_center().child(text),
            _ => line.child(
                div()
                    .ml(px(left * inch))
                    .w(px(width.map_or(column - left * inch, |w| w * inch).max(em)))
                    .child(text),
            ),
        };
        line.into_any_element()
    }

    pub(super) fn stack(
        &self,
        blocks: &[Block],
        frame: &Frame,
        around: Around,
        nest: Nest,
    ) -> (f32, f32, gpui::Div) {
        let mut column = div().flex().flex_col();
        let mut first = 0.;
        let mut previous: Option<f32> = None;
        for block in blocks {
            let (top, bottom) = margins(block, &frame.prose, around.size, nest);
            match previous {
                None => first = top,
                Some(p) => column = column.child(div().h(px(p.max(top)))),
            }
            previous = Some(bottom);
            column = column.child(self.render_block(block, frame, around));
        }
        (first, previous.unwrap_or(0.), column)
    }

    pub(super) fn editable(&self, block: &Block, frame: &Frame, look: Look) -> impl IntoElement {
        let display = self.display_for(block).expect("a text block");
        let length = text::engine_text(block).unwrap_or_default().chars().count();
        let selected = frame.selected_in(block.id, length);
        let selected_bytes = selected.map(|range| {
            text::char_to_byte(&display.text, display.display_offset(range.start))
                ..text::char_to_byte(&display.text, display.display_offset(range.end))
        });
        let to_bytes = |range: Range<usize>| {
            text::char_to_byte(&display.text, display.display_offset(range.start))
                ..text::char_to_byte(&display.text, display.display_offset(range.end))
        };
        let found: Vec<(Range<usize>, bool)> = self.find.as_ref().map_or_else(Vec::new, |find| {
            find.matches
                .iter()
                .enumerate()
                .filter(|(_, m)| m.block == block.id)
                .map(|(at, m)| (to_bytes(m.start..m.end), find.current == Some(at)))
                .collect()
        });
        let misspelled: Vec<Range<usize>> = frame.spell.as_ref().map_or_else(Vec::new, |checker| {
            let caret =
                (frame.focused && frame.head.block == block.id).then_some(frame.head.offset);
            self.misspelled_in(block, checker)
                .into_iter()
                .filter(|word| caret != Some(word.end))
                .map(to_bytes)
                .collect()
        });
        let mentioned: Vec<Range<usize>> = if frame.mentions {
            self.mentions_in(block)
                .into_iter()
                .map(|(range, _)| to_bytes(range))
                .collect()
        } else {
            Vec::new()
        };
        let marked: Vec<(u64, Range<usize>, bool)> = self
            .marks_in(block.id)
            .map(|(id, range, lit)| (id, to_bytes(range), lit))
            .collect();
        let laid_marks = self.marks.laid();
        let mark_color = frame.caret;
        let mention_color = look.color;
        let squiggle = frame.prose.misspelled;
        let runs = runs(&display, &look, &frame.prose, selected_bytes.clone());
        let styled = StyledText::new(display.text.clone()).with_runs(runs);
        let layout = Placed::new(styled.layout().clone(), look.centred);
        let (font_size, line_height) = (look.size, look.line_height);
        let has_caret = frame.head.block == block.id;
        let caret_byte = has_caret.then(|| {
            let mut chars = display.display_offset(frame.head.offset);
            if let (Some(range), Some(composition)) = (&display.composition, &self.composition) {
                chars = range.start
                    + composition
                        .selected
                        .as_ref()
                        .map_or(range.len(), |s| s.end.min(range.len()));
            }
            text::char_to_byte(&display.text, chars)
        });

        let id = block.id;
        let layouts = self.layouts.clone();
        let entity = frame.entity.clone();
        let focus = self.focus.clone();
        let caret_on = frame.focused && frame.caret_shown;
        let reveal = frame.reveal_caret && has_caret;
        let typewriter = frame.lit.is_some();
        let list_state = self.list.clone();
        let selection = frame.prose.selection;
        let (found_color, found_current) = (frame.prose.found, frame.prose.found_current);
        let caret_color = frame.caret;
        let anchor = (has_caret && frame.popover).then(|| self.anchor.clone());

        div()
            .relative()
            .when(look.centred, Styled::text_center)
            .min_h(px(line_height))
            .text_size(px(font_size))
            .line_height(px(line_height))
            .child(
                canvas(
                    {
                        let marked = marked.clone();
                        let layout = layout.clone();
                        move |bounds, _, _| {
                            let mut laid = laid_marks.borrow_mut();
                            for (id, range, _) in marked {
                                laid.insert(id, (layout.clone(), range, bounds));
                            }
                        }
                    },
                    move |bounds, (), window, cx| {
                        layouts
                            .borrow_mut()
                            .insert(id, figure::Laid::Text(layout.clone()));
                        let line_height = layout.line_height();
                        for range in &mentioned {
                            mentions::paint(
                                window,
                                &layout,
                                range.clone(),
                                bounds,
                                font_size,
                                mention_color,
                            );
                        }
                        for (range, current) in &found {
                            let color = if *current { found_current } else { found_color };
                            for rect in range_rects(&layout, range.clone(), bounds, line_height) {
                                window.paint_quad(fill(rect, color).corner_radii(px(2.)));
                            }
                        }
                        for (_, range, lit) in marked.iter().filter(|(_, r, _)| !r.is_empty()) {
                            for rect in line_rects(&layout, range.clone(), bounds, line_height) {
                                if *lit {
                                    window.paint_quad(fill(rect, mark_color.opacity(0.14)));
                                }
                                let y = rect.center().y + px(font_size * 0.6);
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(rect.left(), y),
                                        size(rect.size.width, px(2.)),
                                    ),
                                    mark_color.opacity(if *lit { 1. } else { 0.4 }),
                                ));
                            }
                        }
                        for range in &misspelled {
                            for rect in range_rects(&layout, range.clone(), bounds, line_height) {
                                let y = rect.center().y + px(font_size * 0.45);
                                window.paint_underline(
                                    point(rect.left(), y),
                                    rect.size.width,
                                    &UnderlineStyle {
                                        color: Some(squiggle),
                                        thickness: px(1.),
                                        wavy: true,
                                    },
                                );
                            }
                        }
                        let rects = selected_bytes.map_or_else(Vec::new, |range| {
                            range_rects(&layout, range, bounds, line_height)
                        });
                        for rect in &rects {
                            window.paint_quad(fill(*rect, selection));
                        }
                        let Some(byte) = caret_byte else { return };
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, entity.clone()),
                            cx,
                        );
                        let origin = caret_origin(&layout, byte).unwrap_or(bounds.origin);
                        let caret = Bounds::new(
                            point(origin.x - px(0.75), origin.y),
                            size(px(1.5), line_height),
                        );
                        if caret_on {
                            window.paint_quad(fill(caret, caret_color));
                        }
                        if let Some(anchor) = &anchor {
                            let target = rects
                                .iter()
                                .copied()
                                .reduce(|a, b| a.union(&b))
                                .unwrap_or(caret);
                            if anchor.replace(Some(target)) != Some(target) {
                                entity.update(cx, |_, cx| cx.notify());
                            }
                        }
                        if reveal {
                            if typewriter {
                                centre_in(&list_state, caret, window);
                            } else {
                                reveal_in(&list_state, caret, window);
                            }
                            entity.update(cx, |view, _| view.reveal_caret = false);
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .child(styled)
    }
}

pub(super) type Decorate = (bool, bool);

pub(super) type Decorations = Rc<HashMap<BlockId, Decoration>>;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Nest {
    Top,
    Quote,
    Item,
}

#[derive(Clone, Copy)]
pub(super) struct Around {
    size: f32,
    color: Hsla,
    italic: bool,
    weight: FontWeight,
    centred: bool,
}

pub(super) struct Look {
    size: f32,
    line_height: f32,
    family: &'static str,
    weight: FontWeight,
    italic: bool,
    color: Hsla,
    code: bool,
    centred: bool,
}

pub(super) fn margins(block: &Block, prose: &Prose, em: f32, nest: Nest) -> (f32, f32) {
    let both = |m: f32| (m, m);
    match &block.kind {
        BlockKind::Paragraph { .. } if block.figure().is_some() => match nest {
            Nest::Item => both(em * 0.75),
            _ => both(em * 1.5),
        },
        BlockKind::Paragraph { .. } => match nest {
            Nest::Item => (0., 0.),
            Nest::Top if prose.indented => (0., 0.),
            _ => both(em * prose::PARAGRAPH_GAP),
        },
        BlockKind::Heading { level, .. } => {
            let heading = prose.heading(*level);
            let size = em * heading.scale;
            (size * heading.top, size * heading.bottom)
        }
        BlockKind::CodeBlock { .. } => both(em * prose::PRE_SCALE * prose::PRE_GAP),
        BlockKind::Quote { .. } => both(em * prose.quote.scale * prose::QUOTE_GAP),
        BlockKind::List { items, .. } => {
            let item = |blocks: &[Block], first: bool| {
                let edge = if first { blocks.first() } else { blocks.last() };
                let inner = edge.map_or(0., |b| {
                    let (top, bottom) = margins(b, prose, em, Nest::Item);
                    if first { top } else { bottom }
                });
                inner.max(em * prose::ITEM_GAP)
            };
            let list = em * prose::LIST_GAP;
            (
                items
                    .first()
                    .map_or(list, |i| list.max(item(&i.blocks, true))),
                items
                    .last()
                    .map_or(list, |i| list.max(item(&i.blocks, false))),
            )
        }
        BlockKind::ThematicBreak => both(em * prose::RULE_GAP),
        BlockKind::Table { .. } => both(em * 1.5),
        BlockKind::Script { element, .. } => {
            let (top, bottom) = script::lines_around(*element);
            let line = em * script::LEADING;
            (top * line, bottom * line)
        }
        _ => both(em * prose::PARAGRAPH_GAP),
    }
}

pub(super) fn runs(
    display: &BlockDisplay,
    look: &Look,
    prose: &Prose,
    selected: Option<Range<usize>>,
) -> Vec<TextRun> {
    let base = TextStyle {
        color: look.color,
        font_family: look.family.into(),
        font_size: px(look.size).into(),
        line_height: px(look.line_height).into(),
        font_weight: look.weight,
        font_style: if look.italic {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        },
        ..TextStyle::default()
    };
    let mut runs = Vec::new();
    for (range, span) in &display.spans {
        let mut style = styled(&base, *span, look, prose);
        let mut cuts = vec![range.start, range.end];
        if let Some(sel) = &selected {
            cuts.extend(
                [sel.start, sel.end]
                    .into_iter()
                    .filter(|c| range.contains(c)),
            );
        }
        cuts.sort_unstable();
        cuts.dedup();
        for piece in cuts.windows(2) {
            let inside = selected
                .as_ref()
                .is_some_and(|sel| sel.start <= piece[0] && piece[1] <= sel.end);
            let color = style.color;
            if inside {
                style.color = prose.selection_text;
            }
            runs.push(style.to_run(piece[1] - piece[0]));
            style.color = color;
        }
    }
    runs
}

pub(super) fn styled(base: &TextStyle, span: Span, look: &Look, prose: &Prose) -> TextStyle {
    let mut style = base.clone();
    if span.marks.contains(MarkSet::BOLD) {
        style.font_weight = FontWeight::SEMIBOLD;
        style.color = prose.strong;
    }
    if span.marks.contains(MarkSet::ITALIC) {
        style.font_style = FontStyle::Italic;
    }
    if span.marks.contains(MarkSet::STRIKE) {
        style.strikethrough = Some(StrikethroughStyle {
            thickness: px(1.),
            color: Some(style.color),
        });
    }
    if span.link {
        style.color = prose.link;
        style.font_weight = FontWeight::MEDIUM;
        style.underline = Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(prose.link_line),
            wavy: false,
        });
    }
    if look.code || span.marks.contains(MarkSet::CODE) {
        style.font_family = theme::MONO.into();
        style.font_weight = FontWeight::NORMAL;
        style.background_color = Some(prose.code_bg);
        if !look.code {
            style.color = prose.strong;
        }
    }
    if span.composing {
        style.underline = Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(style.color),
            wavy: false,
        });
    }
    style
}

pub(super) fn checkbox(checked: bool, em: f32, prose: &Prose) -> gpui::Div {
    let side = em;
    let mut tick = div()
        .size(px(side))
        .rounded(px(0.25 * em))
        .border(px(1.5))
        .flex()
        .items_center()
        .justify_center();
    if checked {
        tick = tick
            .bg(prose.checked)
            .border_color(prose.checked)
            .text_color(prose.checkmark)
            .text_size(px(0.75 * em))
            .line_height(px(side))
            .child("✓");
    } else {
        tick = tick.border_color(prose.checkbox);
    }
    div().h_full().flex().items_center().child(tick)
}

pub(super) fn ornament(theme: &Theme) -> gpui::Div {
    let size = 1.25 * theme.rem();
    div()
        .w_full()
        .text_center()
        .text_size(px(size))
        .line_height(px(size))
        .text_color(theme.colors().paper_ornament)
        .child("❧")
}

impl EditorView {
    pub(crate) fn begin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = self.title();
        if title != self.window_title {
            self.window_title.clone_from(&title);
            window.set_window_title(&title);
        }
        self.refresh_find();
        let head = self.editor.selection().head;
        let drawn = self.drawn.take();
        if self.reveal_caret
            && let Some(ix) = self.item_of(head.block)
        {
            self.list.unfold_to(ix);
        }
        if self.reveal_caret
            && self.reveal_frames < 4
            && !self.layouts.borrow().contains_key(&head.block)
            && let Some(ix) = self.item_of(head.block)
        {
            let view = self.list.viewport_bounds();
            let drawn_ix = |range: (usize, usize)| range.0 <= ix && ix <= range.1;
            let beside = |range: (usize, usize)| ix + 1 == range.0 || ix == range.1 + 1;
            if let Some(block) = self.list.bounds_for_item(ix) {
                if block.top() >= view.bottom() {
                    self.list.scroll_by(block.top() - view.bottom() + px(80.));
                }
            } else if drawn.is_some_and(drawn_ix) {
            } else if drawn.is_some_and(beside) {
                self.list.scroll_to_reveal_item(ix);
            } else {
                self.list.scroll_to(ix, px(0.));
            }
            self.reveal_frames += 1;
            window.request_animation_frame();
        }
        let caret_drawn = self.layouts.borrow().contains_key(&head.block);
        let focused = self.focus.is_focused(window);
        self.keep_blinking(focused, head, cx);
        let popover = self.popover().filter(|p| {
            matches!(p, Popover::LinkForm | Popover::AltForm) || (focused && caret_drawn)
        });
        match &popover {
            Some(Popover::Slash(trigger, _)) => {
                let key = self.menu_key(trigger);
                if self.menu.shown_for.as_ref() != Some(&key) {
                    self.menu.selected = 0;
                    self.menu.shown_for = Some(key);
                }
            }
            Some(_) => self.menu.shown_for = None,
            None => {
                self.menu.shown_for = None;
                self.anchor.set(None);
            }
        }
        self.popped = popover;
    }

    pub(crate) fn clear_laid(&self) {
        self.layouts.borrow_mut().clear();
        self.marks.laid().borrow_mut().clear();
    }

    pub(crate) fn frame(
        &mut self,
        active: bool,
        page: &BookPage,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Rc<Frame> {
        if !active {
            self.reveal_caret = false;
            self.blink = None;
            self.blink_for = None;
        }
        let theme = &page.theme;
        let document = self.editor.document();
        let selection = self.editor.selection();
        let order: HashMap<BlockId, usize> = text_blocks(document)
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i))
            .collect();
        let (start, end) = selection.ordered(document);
        let index = |p: Position| order.get(&p.block).copied().unwrap_or(0);
        self.decorate
            .set((theme.flavour != Flavour::Paper, theme.indented));
        self.wide = page.wide;
        Rc::new(Frame {
            entity: cx.entity(),
            focused: active && self.focus.is_focused(window),
            caret_shown: self.caret_shown,
            head: selection.head,
            reveal_caret: self.reveal_caret,
            start: (index(start), start),
            end: (index(end), end),
            order,
            prose: Prose::new(theme),
            caret: theme.colors().primary.into(),
            popover: active && self.popped.is_some(),
            spell: crate::spell::checker(cx),
            mentions: self.codex.is_some()
                && cx
                    .global::<crate::store::Store>()
                    .writing_flag("codexHighlight", false),
            dimmed: self.focus_mode && !active,
            lit: (self.focus_mode && active)
                .then(|| self.top_level_of(selection.head.block))
                .flatten(),
            measure: page.measure,
            viewport: f32::from(page.viewport),
        })
    }

    pub(crate) fn block_count(&self) -> usize {
        self.items.len()
    }

    pub(crate) fn note_drawn(&self, item: usize) {
        self.drawn.set(Some(
            self.drawn
                .get()
                .map_or((item, item), |(a, b)| (a.min(item), b.max(item))),
        ));
    }

    pub(crate) fn draw_block(
        &self,
        i: usize,
        frame: &Frame,
        page: &BookPage,
        cx: &App,
    ) -> AnyElement {
        let blocks = self.editor.document().blocks();
        let Some(block) = blocks.get(i) else {
            return div().into_any_element();
        };
        let prose = &frame.prose;
        let at = |i: usize| margins(&blocks[i], prose, prose.size, Nest::Top);
        let (top, bottom) = at(i);
        let top = if i == 0 { top } else { at(i - 1).1.max(top) };
        let last = i + 1 == blocks.len();
        let bottom = if last { bottom } else { 0. };
        let body = if blocks.len() == 1
            && self.engine_text(block.id).is_empty()
            && block.kind.script_element().is_none()
        {
            self.render_placeholder(block, frame, &page.theme)
        } else {
            self.render_block(block, frame, Around::body(prose))
        };
        let choice = last
            .then(|| self.format_choice(cx))
            .flatten()
            .map(|screenplay| Self::render_format_choice(screenplay, &page.theme, &frame.entity));
        let dimmed = frame.dimmed || frame.lit.is_some_and(|lit| lit != block.id);
        div()
            .pt(px(top))
            .pb(px(bottom))
            .when(dimmed, |item| item.opacity(0.3))
            .child(body)
            .children(choice)
            .into_any_element()
    }

    pub(crate) fn wire(
        &self,
        root: gpui::Stateful<gpui::Div>,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (focus, entity) = (self.focus.clone(), cx.entity());
        let typing_off_screen = canvas(
            |_, _, _| {},
            move |bounds, (), window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, entity), cx);
            },
        )
        .absolute()
        .size_0();
        root.key_context("Editor")
            .track_focus(&self.focus)
            .child(typing_off_screen)
            .on_drop(
                cx.listener(|view, paths: &gpui::ExternalPaths, window, cx| {
                    view.drop_files(paths, window, cx);
                }),
            )
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete_forward))
            .on_action(cx.listener(Self::delete_word_backward))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::line_start))
            .on_action(cx.listener(Self::line_end))
            .on_action(cx.listener(Self::document_start_action))
            .on_action(cx.listener(Self::document_end_action))
            .on_action(cx.listener(Self::select_document_start))
            .on_action(cx.listener(Self::select_document_end))
            .on_action(cx.listener(Self::paragraph_up))
            .on_action(cx.listener(Self::paragraph_down))
            .on_action(cx.listener(Self::select_paragraph_up))
            .on_action(cx.listener(Self::select_paragraph_down))
            .on_action(cx.listener(Self::inline_code))
            .on_action(cx.listener(Self::script_scene_heading))
            .on_action(cx.listener(Self::script_action))
            .on_action(cx.listener(Self::script_character))
            .on_action(cx.listener(Self::script_parenthetical))
            .on_action(cx.listener(Self::script_dialogue))
            .on_action(cx.listener(Self::script_transition))
            .on_action(cx.listener(Self::script_centered))
            .on_action(cx.listener(Self::heading_1))
            .on_action(cx.listener(Self::heading_2))
            .on_action(cx.listener(Self::heading_3))
            .on_action(cx.listener(Self::body_text))
            .on_action(cx.listener(Self::bulleted_list))
            .on_action(cx.listener(Self::numbered_list))
            .on_action(cx.listener(Self::paste_plain))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::select_line_start))
            .on_action(cx.listener(Self::select_line_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::bold))
            .on_action(cx.listener(Self::italic))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::save))
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::edit_link_action))
            .on_key_down(cx.listener(|view, _: &gpui::KeyDownEvent, _, cx| view.clear_hover(cx)))
            .cursor(if self.resize.is_some() {
                CursorStyle::ResizeLeftRight
            } else {
                CursorStyle::IBeam
            })
    }

    pub(crate) fn overlays(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let popover = self.popped.take();
        let dragging = (self.selecting || self.resize.is_some()).then(|| {
            let entity = cx.entity();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                        if phase == gpui::DispatchPhase::Bubble {
                            entity.update(cx, |view, cx| view.mouse_move(event, cx));
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element()
        });
        dragging
            .into_iter()
            .chain(self.render_hover_card(theme, cx))
            .chain(self.render_popover(popover, theme, cx))
            .collect()
    }
}

pub struct BookPage {
    pub theme: Theme,
    pub viewport: Pixels,
    pub measure: f32,
    pub wide: bool,
    padding: f32,
    rim: Option<Hsla>,
}

impl BookPage {
    pub fn new(theme: Theme, list: &ListState, window: &Window) -> Self {
        let padding = theme.page_width.padding(theme.layout().writer_padding_x);
        let shown = list.viewport_bounds().size.width;
        let available = f32::from(if shown > px(0.) {
            shown
        } else {
            window.viewport_size().width
        });
        let rim = (theme.flavour == Flavour::Paper).then(|| {
            theme
                .colors()
                .writer_surface_shadow
                .first()
                .map_or(gpui::transparent_black(), |s| s.color.into())
        });
        Self {
            viewport: window.viewport_size().height,
            wide: window.viewport_size().width >= px(768.),
            measure: (theme.page_width.fit(available) - 2. * padding).max(80.),
            padding,
            rim,
            theme,
        }
    }

    pub fn sheet(&self, content: AnyElement, first: bool, last: bool) -> AnyElement {
        let mut page = div()
            .w(px(PageWidth::NARROWEST))
            .min_w(gpui::relative(self.theme.page_width.share()))
            .max_w_full()
            .flex_none()
            .px(px(self.padding))
            .bg(self.theme.colors().writer_surface_bg)
            .child(content);
        if let Some(rim) = self.rim {
            page = page.border_l_1().border_r_1().border_color(rim);
            if first {
                page = page.border_t_1().rounded_t(px(6.));
            }
            if last {
                page = page.border_b_1().rounded_b(px(6.));
            }
        }
        div()
            .w_full()
            .flex()
            .justify_center()
            .child(page)
            .into_any_element()
    }

    pub fn list(
        &self,
        state: &ListState,
        draw: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> gpui::List {
        let rem = self.theme.rem();
        list(state.clone(), draw)
            .size_full()
            .when(self.rim.is_some(), |list| {
                list.pt(px(1.5 * rem)).pb(px(3. * rem))
            })
    }

    pub fn body_color(&self) -> Hsla {
        Prose::new(&self.theme).body
    }

    pub fn title(&self, name: &str, byline: &str) -> AnyElement {
        title_block(name, byline, self.wide, &self.theme).into_any_element()
    }

    pub fn part(&self, label: &str, level: u8) -> AnyElement {
        let prose = Prose::new(&self.theme);
        let heading = prose.heading(level);
        let size = prose.size * heading.scale;
        let mut part = div()
            .pt(px((size * heading.top).max(prose.size * 2.)))
            .w_full()
            .font_family(heading.family)
            .font_weight(heading.weight)
            .text_size(px(size))
            .line_height(px(size * heading.line_height))
            .text_color(heading.color)
            .child(label.to_string());
        if heading.italic {
            part = part.italic();
        }
        if heading.centred {
            part = part.text_center();
        }
        part.into_any_element()
    }

    pub fn ground(&self) -> Hsla {
        let c = self.theme.colors();
        if self.theme.flavour == Flavour::Paper {
            c.writer_surface_bg.into()
        } else {
            c.page.into()
        }
    }

    pub fn faded(&self, content: AnyElement) -> AnyElement {
        let paper = self.ground();
        let fade = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(3.5 * self.theme.rem()))
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(paper.opacity(0.), 0.),
                gpui::linear_color_stop(paper.opacity(0.9), 1.),
            ));
        div()
            .relative()
            .child(content)
            .child(fade)
            .into_any_element()
    }

    pub fn footer(&self) -> AnyElement {
        EditorView::render_footer(&self.theme, self.viewport)
    }
}

impl Render for EditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.begin(window, cx);
        self.clear_laid();
        let theme = theme::theme(cx);
        if self.page_width != theme.page_width {
            self.page_width = theme.page_width;
            self.list.remeasure();
        }
        if self.list.viewport_bounds().size.width == px(0.) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        let page = Rc::new(BookPage::new(theme, self.list.list(), window));
        let frame = self.frame(true, &page, window, cx);
        let body = frame.prose.body;
        let entity = cx.entity();
        let blocks = page.list(self.list.list(), {
            let page = page.clone();
            move |ix, _, cx| {
                let view = entity.read(cx);
                view.note_drawn(ix);
                let footer = HEADER + view.block_count();
                let content = if ix < HEADER {
                    view.render_header(&page.theme, page.viewport)
                } else if ix >= footer {
                    page.footer()
                } else {
                    view.draw_block(ix - HEADER, &frame, &page, cx)
                };
                page.sheet(content, ix == 0, ix == footer)
            }
        });

        self.wire(div().id("editor"), cx)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::right_click))
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button.is_none() {
                    view.hover_mentions(event.position, cx);
                }
            }))
            .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                if !*hovered {
                    view.pointer_left(cx);
                }
            }))
            .on_scroll(cx.listener(|view, _: &gpui::ScrollEvent, _, cx| view.clear_hover(cx)))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .size_full()
            .text_color(body)
            .font_family(theme::SERIF)
            .child(blocks)
            .children(self.overlays(&page.theme, cx))
    }
}

fn title_block(name: &str, byline: &str, wide: bool, theme: &Theme) -> gpui::Div {
    let colors = theme.colors();
    let layout = theme.layout();
    let paper = theme.flavour == Flavour::Paper;
    let size = if wide {
        layout.writer_title_size_md
    } else {
        layout.writer_title_size
    };
    let look = theme.title();
    let rem = theme.rem();
    let (color, text) = match (name.is_empty(), paper) {
        (false, true) => (colors.paper_ink.into(), name.to_string()),
        (false, false) => (colors.foreground.into(), name.to_string()),
        (true, true) => (Hsla::from(colors.paper_meta).opacity(0.5), UNTITLED.into()),
        (true, false) => (
            Hsla::from(colors.muted_foreground).opacity(0.35),
            UNTITLED.into(),
        ),
    };
    let mut title = div()
        .w_full()
        .font_family(look.family)
        .text_size(px(size))
        .line_height(px((size * look.leading).round()))
        .font_weight(look.weight)
        .text_color(color)
        .child(text);
    if look.italic {
        title = title.italic();
    }
    let header = div().flex().flex_col().pt(px(layout.writer_padding_y));
    let gap = div()
        .flex_none()
        .h(px(layout.writer_gap_title + layout.writer_editor_pt));
    if !paper {
        return header.child(title).child(gap);
    }
    let rule = || {
        div()
            .mx_auto()
            .w(px(4. * rem))
            .h(px(1.))
            .bg(colors.paper_ornament)
    };
    header
        .child(rule())
        .child(title.text_center().py(px((1.75 * rem).round())))
        .child(rule())
        .child(
            div()
                .mt(px(1.5 * rem))
                .mb(px(2. * rem))
                .text_center()
                .font_family(theme::SERIF)
                .text_size(px(0.95 * rem))
                .line_height(px(0.95 * rem * 1.4))
                .text_color(colors.paper_meta)
                .child(byline.to_string()),
        )
        .child(gap)
}

impl Around {
    fn body(prose: &Prose) -> Self {
        Self {
            size: prose.size,
            color: prose.body,
            italic: false,
            weight: FontWeight::NORMAL,
            centred: true,
        }
    }

    fn text(&self, line_height: f32) -> Look {
        Look {
            size: self.size,
            line_height,
            family: theme::SERIF,
            weight: self.weight,
            italic: self.italic,
            color: self.color,
            code: false,
            centred: false,
        }
    }
}
