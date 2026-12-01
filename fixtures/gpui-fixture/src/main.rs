//! A tiny GPUI app that `gentle-view` drives from the outside.
//!
//! It exists only for the Windows spike in `docs/spikes/windows.md`: it is an
//! ordinary GPUI binary with no `gentle-view` code inside it, and every widget
//! it draws carries an accessibility role and name, so a screenshot and a UI
//! Automation tree can prove that input arrived.
//!
//! What it draws, top to bottom:
//!
//! - a window titled `gentle-view gpui fixture`;
//! - a text input (`Role::TextInput`, name `Message`) that accepts typed text;
//! - a `Save` button (`Role::Button`) that copies the input into a visible
//!   `saved: ...` label;
//! - `ctrl+shift+p`, which toggles a palette overlay (`Role::Dialog`);
//! - a `last action: ...` line, which every accepted action updates.
//!
//! Run it with `cargo +stable-x86_64-pc-windows-msvc run`.

use std::ops::Range;

use gpui::{
    actions, div, fill, prelude::*, px, relative, rgb, size, text, App, Bounds, Context, Element,
    ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, GlobalElementId,
    InspectorElementId, KeyBinding, LayoutId, Pixels, Point, SharedString, Style, UTF16Selection,
    Window, WindowBounds, WindowOptions,
};
use gpui_platform::application;

actions!(fixture, [TogglePalette]);

/// The window title, and the accessible name of the root element.
const TITLE: &str = "gentle-view gpui fixture";

fn main() {
    application().run(|cx: &mut App| {
        cx.bind_keys([KeyBinding::new("ctrl-shift-p", TogglePalette, None)]);

        let bounds = Bounds::centered(None, size(px(720.), px(460.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(gpui::TitlebarOptions {
                    title: Some(TITLE.into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Fixture::new(window, cx)),
        )
        .expect("the fixture window opens");

        cx.activate(true);
    });
}

struct Fixture {
    focus_handle: FocusHandle,
    /// Everything that was typed into the input, in reading order.
    content: SharedString,
    /// The last text the input held when `Save` was pressed.
    saved: SharedString,
    /// The last action the app accepted, so a screenshot can show it.
    last_action: SharedString,
    palette_open: bool,
}

impl Fixture {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        Self {
            focus_handle,
            content: SharedString::default(),
            saved: SharedString::from("saved: (nothing yet)"),
            last_action: SharedString::from("last action: none"),
            palette_open: false,
        }
    }

    fn toggle_palette(&mut self, _: &TogglePalette, _window: &mut Window, cx: &mut Context<Self>) {
        self.palette_open = !self.palette_open;
        self.note("ctrl+shift+p", cx);
    }

    fn save(&mut self, _: &gpui::ClickEvent, _window: &mut Window, cx: &mut Context<Self>) {
        self.saved = SharedString::from(format!("saved: {}", self.content));
        self.note("Save clicked", cx);
    }

    /// Record an accepted action, so the window itself shows that it arrived.
    fn note(&mut self, what: &str, cx: &mut Context<Self>) {
        self.last_action = SharedString::from(format!("last action: {what}"));
        cx.notify();
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let start = self.content[..range.start].encode_utf16().count();
        start..start + self.content[range.clone()].encode_utf16().count()
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        let mut utf8 = 0;
        let mut utf16 = 0;
        for character in self.content.chars() {
            if utf16 >= range_utf16.start {
                break;
            }
            utf16 += character.len_utf16();
            utf8 += character.len_utf8();
        }
        let start = utf8;
        for character in self.content[start..].chars() {
            if utf16 >= range_utf16.end {
                break;
            }
            utf16 += character.len_utf16();
            utf8 += character.len_utf8();
        }
        start..utf8
    }
}

impl EntityInputHandler for Fixture {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        // The fixture has no caret the user can move: text is always appended.
        let end = self.content.len();
        Some(UTF16Selection {
            range: self.range_to_utf16(&(end..end)),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        None
    }

    fn unmark_text(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let end = self.content.len();
        let range = range_utf16
            .as_ref()
            .map(|range| self.range_from_utf16(range))
            .unwrap_or(end..end);
        self.content = SharedString::from(format!(
            "{}{new_text}{}",
            &self.content[..range.start],
            &self.content[range.end..]
        ));
        if !new_text.is_empty() {
            self.note("typing", cx);
        } else {
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_text_in_range(range_utf16, new_text, window, cx);
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct InputField {
    entity: Entity<Fixture>,
    focus_handle: FocusHandle,
}

impl IntoElement for InputField {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for InputField {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = px(30.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _window: &mut Window,
        _cx: &mut App,
    ) -> () {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut (),
        _prepaint: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.paint_quad(fill(bounds, rgb(0x313244)));
        // This is what makes Windows' `WM_CHAR` reach `Fixture::replace_text_in_range`.
        window.handle_input(
            &self.focus_handle,
            ElementInputHandler::new(bounds, self.entity.clone()),
            cx,
        );
    }
}

impl Render for Fixture {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette_open = self.palette_open;

        div()
            .id("root")
            .role(gpui::Role::Application)
            .aria_label(TITLE)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::toggle_palette))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(0x1e1e2e))
            .text_color(rgb(0xcdd6f4))
            .child(
                div()
                    .id("heading")
                    .role(gpui::Role::Heading)
                    .aria_level(1)
                    .aria_label(TITLE)
                    .text_xl()
                    .child(text!(TITLE)),
            )
            .child(
                div()
                    .id("message-field")
                    .role(gpui::Role::TextInput)
                    .aria_label("Message")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(InputField {
                        entity: cx.entity(),
                        focus_handle: self.focus_handle.clone(),
                    })
                    .child(
                        div()
                            .id("message-value")
                            .role(gpui::Role::Label)
                            .aria_label(SharedString::from(format!("value: {}", self.content)))
                            .child(text!(format!("value: {}", self.content))),
                    ),
            )
            .child(
                div()
                    .id("save")
                    .role(gpui::Role::Button)
                    .aria_label("Save")
                    .focusable()
                    .tab_stop(true)
                    .w(px(120.))
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(0x89b4fa))
                    .text_color(rgb(0x1e1e2e))
                    .cursor_pointer()
                    .on_click(cx.listener(Self::save))
                    .child(text!("Save")),
            )
            .child(
                div()
                    .id("saved")
                    .role(gpui::Role::Label)
                    .aria_label(self.saved.clone())
                    .child(text!(self.saved.clone())),
            )
            .child(
                div()
                    .id("last-action")
                    .role(gpui::Role::Label)
                    .aria_label(self.last_action.clone())
                    .child(text!(self.last_action.clone())),
            )
            .when(palette_open, |root| {
                root.child(
                    div()
                        .id("palette")
                        .role(gpui::Role::Dialog)
                        .aria_label("Command palette")
                        .absolute()
                        .top(px(80.))
                        .left(px(80.))
                        .w(px(320.))
                        .p_3()
                        .rounded_md()
                        .bg(rgb(0x45475a))
                        .text_color(rgb(0xcdd6f4))
                        .child(text!("Command palette (ctrl+shift+p toggles)")),
                )
            })
    }
}
