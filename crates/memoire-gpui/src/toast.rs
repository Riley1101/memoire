//! Toasts (`toast.js` over svelte-sonner): a line in the bottom-right corner
//! that says what just happened, sometimes with a button such as Undo. They go
//! by themselves after a few seconds, but not while the pointer is over them.
//!
//! Anything can raise one with [`show`]; the shell draws the stack.

use gpui::{
    App, AppContext, Context, Entity, FontWeight, Global, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Task, Window, div, px,
};
use std::rc::Rc;
use std::time::Duration;

use crate::icons::{IconName, icon};
use crate::theme;
use crate::ui::Chrome;

/// How long a toast stays: sonner's default.
const SHOWN_FOR: Duration = Duration::from_millis(4000);
/// After the pointer leaves the stack, how long the ones that were due stay.
const GRACE: Duration = Duration::from_millis(1500);
/// The most toasts on screen at once; older ones give way.
const MOST: usize = 3;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Success,
    Error,
}

type Action = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Toast {
    kind: Kind,
    message: SharedString,
    description: Option<SharedString>,
    action: Option<(SharedString, Action)>,
    /// Stays until it's closed or acted on, rather than going by itself.
    persistent: bool,
}

impl Toast {
    fn new(kind: Kind, message: impl Into<SharedString>) -> Self {
        Self {
            kind,
            message: message.into(),
            description: None,
            action: None,
            persistent: false,
        }
    }

    pub fn success(message: impl Into<SharedString>) -> Self {
        Self::new(Kind::Success, message)
    }

    pub fn error(message: impl Into<SharedString>) -> Self {
        Self::new(Kind::Error, message)
    }

    /// Stays until it's closed or its button is pressed: for something the
    /// writer should get round to, such as an update waiting for a restart.
    pub fn persistent(mut self) -> Self {
        self.persistent = true;
        self
    }

    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        // System errors can end in a line break, which would draw as an
        // empty last line.
        let text: SharedString = text.into();
        let trimmed = text.trim_end();
        self.description = Some(if trimmed.len() == text.len() {
            text
        } else {
            trimmed.to_string().into()
        });
        self
    }

    /// A button; pressing it closes the toast and then runs `f`.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Rc::new(f)));
        self
    }
}

struct Shown {
    id: u64,
    toast: Toast,
    /// Its time ran out while the pointer was over the stack.
    due: bool,
    _timer: Option<Task<()>>,
}

pub struct Toasts {
    items: Vec<Shown>,
    next: u64,
    hovered: bool,
    _grace: Option<Task<()>>,
}

struct Host(Entity<Toasts>);
impl Global for Host {}

/// Makes the stack and lets [`show`] reach it.
pub fn init(cx: &mut App) -> Entity<Toasts> {
    let toasts = cx.new(|_| Toasts {
        items: Vec::new(),
        next: 0,
        hovered: false,
        _grace: None,
    });
    cx.set_global(Host(toasts.clone()));
    toasts
}

/// Raises a toast.
pub fn show(toast: Toast, cx: &mut App) {
    if let Some(host) = cx.try_global::<Host>() {
        let toasts = host.0.clone();
        toasts.update(cx, |toasts, cx| toasts.push(toast, cx));
    }
}

impl Toasts {
    fn push(&mut self, toast: Toast, cx: &mut Context<Self>) {
        let id = self.next;
        self.next += 1;
        let timer = (!toast.persistent).then(|| {
            cx.spawn(async move |toasts, cx| {
                cx.background_executor().timer(SHOWN_FOR).await;
                toasts.update(cx, |toasts, cx| toasts.expire(id, cx)).ok();
            })
        });
        self.items.push(Shown {
            id,
            toast,
            due: false,
            _timer: timer,
        });
        // The oldest give way.
        if self.items.len() > MOST {
            self.items.drain(..self.items.len() - MOST);
        }
        cx.notify();
    }

    fn expire(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.hovered {
            if let Some(shown) = self.items.iter_mut().find(|shown| shown.id == id) {
                shown.due = true;
            }
            return;
        }
        self.close(id, cx);
    }

    fn close(&mut self, id: u64, cx: &mut Context<Self>) {
        self.items.retain(|shown| shown.id != id);
        // Gone from under the pointer, the stack hears no hover-out: without
        // this the next toasts would wait for one forever.
        if self.items.is_empty() {
            self.hovered = false;
        }
        cx.notify();
    }

    fn hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.hovered = hovered;
        self._grace = (!hovered && self.items.iter().any(|shown| shown.due)).then(|| {
            cx.spawn(async move |toasts, cx| {
                cx.background_executor().timer(GRACE).await;
                toasts
                    .update(cx, |toasts, cx| {
                        if !toasts.hovered {
                            toasts.items.retain(|shown| !shown.due);
                            cx.notify();
                        }
                    })
                    .ok();
            })
        });
    }
}

impl Render for Toasts {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme::theme(cx);
        let c = theme.colors();
        let l = theme.layout();
        let mut stack = div()
            .id("toasts")
            // The stack, not each toast, takes the pointer: a toast's own
            // block would hide the hover the stack waits with.
            .occlude()
            .absolute()
            .bottom(px(20.))
            .right(px(20.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .w(px(356.))
            .on_hover(cx.listener(|toasts, hovered: &bool, _, cx| toasts.hover(*hovered, cx)));
        for shown in &self.items {
            let id = shown.id;
            let toast = &shown.toast;
            let (glyph, tint) = match toast.kind {
                Kind::Success => (IconName::CircleCheck, c.success),
                Kind::Error => (IconName::CircleAlert, c.destructive),
            };
            let action = toast.action.as_ref().map(|(label, f)| {
                let f = f.clone();
                // Text, not a filled button: a toast never outweighs the page.
                let (hover, fill) = (c.primary_hover, c.fill);
                div()
                    .id(("toast-action", id))
                    .flex()
                    .flex_none()
                    .items_center()
                    .h(px(26.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .text_color(c.primary)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(move |s| s.bg(fill).text_color(hover))
                    .cursor_pointer()
                    .child(label.clone())
                    .on_click(cx.listener(move |toasts, _, window, cx| {
                        toasts.close(id, cx);
                        // Run outside this update: the action may raise a toast.
                        let f = f.clone();
                        window.defer(cx, move |window, cx| f(window, cx));
                    }))
            });
            let group: SharedString = format!("toast-{id}").into();
            let muted = c.muted_foreground;
            let close = div()
                .id(("toast-close", id))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(20.))
                .rounded_full()
                .invisible()
                .group_hover(group.clone(), |s| s.visible())
                .hover(move |s| s.bg(c.fill))
                .cursor_pointer()
                .child(icon(IconName::X, 12., 2.).text_color(muted))
                .on_click(cx.listener(move |toasts, _, _, cx| toasts.close(id, cx)));
            stack = stack.child(
                div()
                    .id(("toast", id))
                    .group(group)
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(52.))
                    .px(px(14.))
                    .py(px(10.))
                    .rounded(px(l.radius_group))
                    .glass(&theme)
                    .border_1()
                    .border_color(c.hair)
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(c.foreground)
                    .child(icon(glyph, 16., 2.).flex_none().text_color(tint))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(toast.message.clone()),
                            )
                            .children(toast.description.clone().map(|text| {
                                div()
                                    .text_size(px(12.))
                                    .text_color(c.muted_foreground)
                                    .child(text)
                            })),
                    )
                    .children(action)
                    .child(close),
            );
        }
        stack
    }
}
