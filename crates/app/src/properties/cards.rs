// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The cards (General and Times in the two columns; a shortcut's target, Attributes, where
//! the space goes and Details as full-width bands under them) and the rows and controls
//! they are built from.

use arke_core::dirsize::Category;
use arke_core::filetype::FileKind;
use arke_core::format::format_size;
use gpui::{
    AnimationExt as _, AnyElement, App, ClickEvent, Context, MouseButton, MouseDownEvent,
    SharedString, Window, anchored, deferred, div, point, prelude::*, px, relative, svg,
};
use rust_i18n::t;

use super::{
    Counting, DetailsState, Drive, EST_GAP, EST_HEADING, EST_LINE, FieldMenu, HashState,
    Properties, TARGET_MAX_LINES, Tri,
};
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::components::{CheckState, Checkbox, MenuRow};
use crate::keynav::KeyStop as _;
use crate::shell::{ATTR_HIDDEN, ATTR_READONLY};
use crate::theme::{self, UiFont as _};

/// Width of the labels in the rows.
const LABEL_W: gpui::Pixels = px(100.);
/// Width of the labels in the Details card, whose field names are longer.
const DETAIL_LABEL_W: gpui::Pixels = px(160.);
/// The same in its two-column layout, where each field has half the card.
const DETAIL_CELL_LABEL_W: gpui::Pixels = px(118.);

/// A row of a card, with the height it is drawn at (to size the window).
struct CardRow {
    element: AnyElement,
    height: f32,
}

const ROW_H: f32 = 42.;

/// The rows a shortcut's target text wraps to in its full-width box, for sizing the
/// window: about 80 characters a row there, at most [`TARGET_MAX_LINES`]. Only an
/// estimate (the box itself measures); a narrow window wraps sooner and scrolls.
fn target_rows(text: &str) -> usize {
    text.chars().count().div_ceil(80).clamp(1, TARGET_MAX_LINES)
}

/// `element` with a right-click menu to copy the field: its value, its name, or both.
/// The left click is the element's own (a link still goes where it went); the right one
/// only opens the menu. No Tab stop is added: a field is not a control.
fn copyable_element(
    element: AnyElement,
    label: String,
    value: String,
    cx: &mut Context<Properties>,
) -> AnyElement {
    div()
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.open_field_menu(label.clone(), value.clone(), event.position, cx);
            }),
        )
        .child(element)
        .into_any_element()
}

impl CardRow {
    /// The row with [`copyable_element`]'s right-click copy menu.
    fn copyable(self, label: String, value: String, cx: &mut Context<Properties>) -> Self {
        let height = self.height;
        Self {
            element: copyable_element(self.element, label, value, cx),
            height,
        }
    }
}

/// The row layout of every card: label on the left, the value (and what goes with it) after it.
fn field(label: String, value: AnyElement, height: f32) -> CardRow {
    field_w(label, value, height, LABEL_W)
}

/// [`field`] with the label column `label_w` wide.
fn field_w(label: String, value: AnyElement, height: f32, label_w: gpui::Pixels) -> CardRow {
    // What's on the right is read with the row's label ("Size, 3 B"; "Location, C:\...").
    let a11y = crate::a11y::active();
    CardRow {
        element: div()
            .min_h(px(ROW_H))
            .px(theme::s_16())
            .py(theme::s_8())
            .flex()
            .items_center()
            .gap(theme::s_16())
            .when(a11y, |d| {
                d.child(crate::a11y::label_scope(label.clone().into()))
            })
            .child(
                div()
                    .w(label_w)
                    .flex_none()
                    .text_size(theme::fs_13())
                    .text_color(theme::text_muted())
                    .child(label),
            )
            .child(div().flex_1().min_w_0().child(value))
            .when(a11y, |d| d.child(crate::a11y::end_label_scope()))
            .into_any_element(),
        height: height.max(ROW_H),
    }
}

/// A row with a single control (a check box), no label column.
fn wide(element: AnyElement, height: f32) -> CardRow {
    CardRow {
        element: div()
            .min_h(px(ROW_H))
            .px(theme::s_16())
            .py(theme::s_8())
            .flex()
            .items_center()
            .child(element)
            .into_any_element(),
        height: height.max(ROW_H),
    }
}

/// A labelled control inline in a strip row (the attributes card): the label beside its
/// control, read with it as a [`field`] row's is, without the row's label column.
fn mini_field(label: String, value: AnyElement) -> AnyElement {
    let a11y = crate::a11y::active();
    div()
        .flex()
        .items_center()
        .gap(theme::s_12())
        .when(a11y, |d| {
            d.child(crate::a11y::label_scope(label.clone().into()))
        })
        .child(
            div()
                .flex_none()
                .text_size(theme::fs_13())
                .text_color(theme::text_muted())
                .child(label),
        )
        .child(value)
        .when(a11y, |d| d.child(crate::a11y::end_label_scope()))
        .into_any_element()
}

fn text_value(id: &'static str, text: impl Into<SharedString>) -> AnyElement {
    let text: SharedString = text.into();
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_row_text(text.clone())
        .min_w_0()
        .text_size(theme::fs_13())
        .text_color(theme::text())
        .child(text)
        .into_any_element()
}

fn problem_text(id: &'static str, text: &str) -> CardRow {
    CardRow {
        element: div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .a11y_live(gpui::Role::Alert, text.to_owned())
            .px(theme::s_16())
            .py(theme::s_8())
            .text_size(theme::fs_12())
            .text_color(theme::danger())
            .child(text.to_owned())
            .into_any_element(),
        height: 32.,
    }
}

/// A card like the settings page's: icon and title above, a box of rows below, a line between
/// the rows. Returns the card and its height.
fn card(icon: Icon, title: String, rows: Vec<CardRow>) -> (AnyElement, f32) {
    let height = EST_HEADING + rows.iter().map(|r| r.height).sum::<f32>() + EST_GAP;
    let element = div()
        .flex()
        .flex_col()
        .child(
            div()
                .pt(theme::s_4())
                .pb(theme::s_8())
                .px(theme::s_4())
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(
                    svg()
                        .path(icon.path())
                        .flex_none()
                        .size(theme::icon())
                        .text_color(theme::text_muted()),
                )
                .child(
                    div()
                        .text_size(theme::fs_13())
                        .font_weight(theme::FW_STRONG)
                        .text_color(theme::text_muted())
                        .child(title),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(theme::r_8())
                .bg(theme::card())
                .border_1()
                .border_color(theme::line())
                .overflow_hidden()
                .children(rows.into_iter().enumerate().map(|(ix, row)| {
                    div()
                        .when(ix > 0, |d| d.border_t_1().border_color(theme::line()))
                        .child(row.element)
                })),
        )
        .into_any_element();
    (element, height)
}

/// A text button, like the settings page's.
pub(super) fn button(
    id: &'static str,
    label: impl std::fmt::Display,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    crate::components::Button::new(id, label.to_string())
        .in_row()
        .key_stop()
        .on_click(on_click)
        .into_any_element()
}

/// [`button`] on the focus handle `focus`, which the control drawn in its place next keeps: the
/// keyboard stays on the row when the button is swapped for another (#795).
fn button_on(
    id: &'static str,
    label: impl std::fmt::Display,
    focus: &gpui::FocusHandle,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    crate::components::Button::new(id, label.to_string())
        .in_row()
        .key_stop()
        .track_focus(focus)
        .on_click(on_click)
        .into_any_element()
}

/// A link-like click target (accent text), on the focus handle `focus` when given (see
/// [`button_on`]).
fn link(
    id: &'static str,
    text: impl Into<SharedString>,
    focus: Option<&gpui::FocusHandle>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let text: SharedString = text.into();
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .a11y_row_button(text.clone())
        .key_stop()
        .when_some(focus, |d, focus| {
            d.track_focus(&focus.clone().tab_stop(true))
        })
        .flex_none()
        .cursor_pointer()
        .text_size(theme::fs_12())
        .text_color(theme::signal())
        .hover(gpui::Styled::underline)
        .child(text)
        .on_click(on_click)
        .into_any_element()
}

/// A check box row of the Attributes card: a Tab stop of the window, toggled by Space (and by
/// Enter, as every check box in Arke), read as a check box with its state, mixed included (#795).
fn check_row(
    id: &'static str,
    label: String,
    state: Tri,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let state = match state {
        Tri::Off => CheckState::Unchecked,
        Tri::Mixed => CheckState::Mixed,
        Tri::On => CheckState::Checked,
    };
    Checkbox::new(id, label.clone(), state)
        .key_stop()
        .on_toggle(on_toggle)
        .child(
            div()
                .text_size(theme::fs_13())
                .text_color(theme::text())
                .child(label),
        )
        .into_any_element()
}

/// The color of a category in the space bar: the color its kind of file has in the list.
fn category_color(category: Category) -> gpui::Rgba {
    let kind = match category {
        Category::Code => FileKind::Code,
        Category::Video => FileKind::Video,
        Category::Images => FileKind::Image,
        Category::Documents => FileKind::Document,
        Category::Audio => FileKind::Audio,
        Category::Archives => FileKind::Archive,
        Category::Other => return theme::text_subtle(),
    };
    theme::kind_color(kind)
}

fn category_name(category: Category) -> String {
    match category {
        Category::Code => t!("props.cat_code"),
        Category::Video => t!("props.cat_video"),
        Category::Images => t!("props.cat_images"),
        Category::Documents => t!("props.cat_documents"),
        Category::Audio => t!("props.cat_audio"),
        Category::Archives => t!("props.cat_archives"),
        Category::Other => t!("props.cat_other"),
    }
    .into_owned()
}

impl Properties {
    pub(super) fn general_card(&self, cx: &mut Context<Self>) -> (AnyElement, f32) {
        let mut rows = Vec::new();
        for info in self.info_rows().into_iter().filter(|r| !r.time) {
            let id = info.id;
            let stoppable = info.stoppable;
            let (label, shown) = (info.label.clone(), info.value.clone());
            let value: AnyElement = match info.link {
                Some(path) => div()
                    .id(id)
                    .debug_selector(move || id.to_owned())
                    .a11y_row_button(info.value.clone().into())
                    .key_stop()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .text_size(theme::fs_13())
                    .text_color(theme::signal())
                    .hover(gpui::Styled::underline)
                    .child(info.value)
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        Self::reveal(&path, cx);
                    }))
                    .into_any_element(),
                None => text_value(id, info.value),
            };
            let value = div()
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(value)
                .when(stoppable, |d| {
                    d.child(link(
                        "props-stop",
                        t!("props.stop").to_string(),
                        None,
                        // Stop goes once pressed: the keyboard stays in the window (#795).
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            window.focus(&this.focus, cx);
                            this.stop_counting(cx);
                        }),
                    ))
                })
                .into_any_element();
            let row = field(info.label, value, ROW_H);
            // A row without a name (a count of what couldn't be read) has no field to copy.
            rows.push(if label.is_empty() {
                row
            } else {
                row.copyable(label, shown, cx)
            });
        }
        if let Some(drive) = self.loaded.as_ref().and_then(|l| l.drive.clone()) {
            rows.extend(Self::drive_rows(&drive, cx));
        }
        if let Some(row) = self.opens_with_row(cx) {
            rows.push(row);
            if let Some(e) = self.app_error.as_ref() {
                rows.push(problem_text("props-app-error", e));
            }
        }
        if let Some(row) = self.sharing_row(cx) {
            rows.push(row);
            if let Some(e) = self.share_error.as_ref() {
                rows.push(problem_text("props-share-error", e));
            }
        }
        // A shortcut's target is not here: it is a full-width band under the columns
        // (`shortcut_target_card`), so a long path has the whole window's width.
        // A symbolic link's or junction's target is here too, not only behind "Windows
        // properties".
        if let Some(target) = self.loaded.as_ref().and_then(|l| l.link_target.clone()) {
            rows.push(Self::target_row(
                "props-link-target",
                t!("col.link_target").into_owned(),
                target,
                "",
                cx,
            ));
        }
        card(Icon::Info, t!("props.general").into_owned(), rows)
    }

    /// A shortcut's target as a full-width band under the two columns, not a row of
    /// the General card: in the left column alone the box had half the window and a
    /// long path still showed only its tail, while the Times card on the right keeps
    /// its place untouched. In a narrow window it stacks in the one column, likewise
    /// at the full width. Nothing for anything but a shortcut.
    pub(super) fn shortcut_target_card(&self, cx: &mut Context<Self>) -> Option<(AnyElement, f32)> {
        let loaded = self.loaded.as_ref()?;
        let target = loaded.target.clone()?;
        let mut rows = vec![self.shortcut_target_row(target, &loaded.target_args, cx)];
        if let Some(e) = self.target_error.as_ref() {
            rows.push(problem_text("props-target-error", e));
        }
        Some(card(Icon::Info, t!("props.shortcut_target").into_owned(), rows))
    }

    /// The shortcut's target, editable as in File Explorer's shortcut page: the path
    /// (quoted where it holds a space) and the arguments in a text box, saved on Enter
    /// or on clicking elsewhere, Esc restoring it. Clicking the box only edits;
    /// "Open file location" under it shows the target in a window. Right-click still
    /// copies the whole text. Where the target cannot be written back (not Windows),
    /// the row is the plain link it was. The card's heading is the label, so the box
    /// itself spans the card's whole width.
    fn shortcut_target_row(
        &self,
        target: std::path::PathBuf,
        arguments: &str,
        cx: &mut Context<Self>,
    ) -> CardRow {
        let label = t!("props.shortcut_target").into_owned();
        let shown = crate::shell::shortcut_target_text(&target, arguments);
        let copy = (label, shown.clone());
        if !self.services.shell.edits_shortcut_target() {
            return wide(
                div()
                    .id("props-target")
                    .debug_selector(|| "props-target".to_owned())
                    .a11y_row_button(shown.clone().into())
                    .key_stop()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .cursor_pointer()
                    .text_size(theme::fs_13())
                    .text_color(theme::signal())
                    .hover(gpui::Styled::underline)
                    .child(shown)
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        Self::reveal(&target, cx);
                    }))
                    .into_any_element(),
                ROW_H,
            )
            .copyable(copy.0, copy.1, cx);
        }
        // Stacked, as on Explorer's shortcut page: the box takes the band's whole
        // width (a path beside the button showed only its last few characters),
        // the button under it at the right.
        wide(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme::s_8())
                .child(
                    div()
                        .id("props-target")
                        .debug_selector(|| "props-target".to_owned())
                        .w_full()
                        .min_w_0()
                        .min_h(theme::h_ctl())
                        .px(theme::s_8())
                        .py(theme::s_6())
                        .flex()
                        .items_center()
                        .rounded(theme::r_8())
                        .bg(theme::surface())
                        .border_1()
                        .border_color(if self.target_error.is_some() {
                            theme::danger()
                        } else {
                            theme::line_strong()
                        })
                        .text_size(theme::fs_13())
                        .child(self.target_input.clone()),
                )
                .child(
                    div().flex().justify_end().child(button(
                        "props-target-location",
                        t!("menu.open_file_location"),
                        cx.listener(move |_, _: &ClickEvent, _, cx| {
                            Self::reveal(&target, cx);
                        }),
                    )),
                )
                .into_any_element(),
            // The box at the rows its text wraps to (about 80 characters a row at
            // the band's width), the button under it, the row's own padding.
            ROW_H + 48. + EST_LINE * (target_rows(&copy.1) - 1) as f32,
        )
        .copyable(copy.0, copy.1, cx)
    }

    /// A row naming where an item points, with the arguments a shortcut starts it with
    /// after the path (shown and copied whole, as in File Explorer); clicking it shows
    /// that place in a window.
    fn target_row(
        id: &'static str,
        label: String,
        target: std::path::PathBuf,
        arguments: &str,
        cx: &mut Context<Self>,
    ) -> CardRow {
        let shown = crate::shell::shortcut_target_text(&target, arguments);
        let copy = (label.clone(), shown.clone());
        field(
            label,
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .a11y_row_button(shown.clone().into())
                .key_stop()
                .min_w_0()
                .truncate()
                .cursor_pointer()
                .text_size(theme::fs_13())
                .text_color(theme::signal())
                .hover(gpui::Styled::underline)
                .child(shown)
                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    Self::reveal(&target, cx);
                }))
                .into_any_element(),
            ROW_H + 8.,
        )
        .copyable(copy.0, copy.1, cx)
    }

    fn drive_rows(drive: &Drive, cx: &mut Context<Self>) -> Vec<CardRow> {
        let used = drive.total.saturating_sub(drive.free);
        let fraction = if drive.total == 0 {
            0.
        } else {
            (used as f32 / drive.total as f32).clamp(0., 1.)
        };
        let bar = div()
            .id("props-capacity")
            .debug_selector(|| "props-capacity".to_owned())
            .h(px(10.))
            .w_full()
            .rounded(theme::R_FULL)
            .bg(theme::wash_strong())
            .overflow_hidden()
            .child(
                div()
                    .id("props-capacity-used")
                    .debug_selector(|| "props-capacity-used".to_owned())
                    .h_full()
                    .w(relative(fraction))
                    .rounded(theme::R_FULL)
                    .bg(theme::signal()),
            )
            .into_any_element();
        let mut rows = vec![wide(bar, ROW_H)];
        // An id each: a screen reader keeps one node per id, so a shared one dropped two rows.
        for (id, label, bytes) in [
            ("props-drive-used", t!("props.used"), used),
            ("props-drive-free", t!("props.free"), drive.free),
            ("props-drive-total", t!("props.capacity"), drive.total),
        ] {
            let (label, shown) = (label.into_owned(), Self::size_text(bytes));
            rows.push(
                field(label.clone(), text_value(id, shown.clone()), ROW_H)
                    .copyable(label, shown, cx),
            );
        }
        if !drive.file_system.is_empty() {
            let label = t!("props.file_system").into_owned();
            rows.push(
                field(
                    label.clone(),
                    text_value("props-file-system", drive.file_system.clone()),
                    ROW_H,
                )
                .copyable(label, drive.file_system.clone(), cx),
            );
        }
        rows
    }

    fn opens_with_row(&self, cx: &mut Context<Self>) -> Option<CardRow> {
        self.single()
            .filter(|r| !r.entry.is_dir_like() && !self.is_archived())?;
        let app = self
            .loaded
            .as_ref()
            .and_then(|l| l.app.clone())
            .unwrap_or_else(|| t!("props.no_app").into_owned());
        let label = t!("props.opens_with").into_owned();
        let shown = app.clone();
        Some(
            field(
                label.clone(),
                div()
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(
                    div()
                        .id("props-app")
                        .debug_selector(|| "props-app".to_owned())
                        .a11y_row_text(app.clone().into())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme::fs_13())
                        .text_color(theme::text())
                        .child(app),
                )
                // Only where the system has a chooser to change the default app with.
                .children(self.services.shell.sets_default_app().then(|| {
                    button(
                        "props-change-app",
                        t!("props.change"),
                        cx.listener(|this, _: &ClickEvent, window, _| {
                            this.change_default_app(window);
                        }),
                    )
                }))
                .into_any_element(),
                ROW_H + 4.,
            )
            .copyable(label, shown, cx),
        )
    }

    /// A folder of this computer's: whether it is shared on the network, and Windows' window for
    /// choosing with whom (#2141).
    fn sharing_row(&self, cx: &mut Context<Self>) -> Option<CardRow> {
        let shared = self.loaded.as_ref().and_then(|l| l.shared)?;
        let text = if shared {
            t!("props.shared")
        } else {
            t!("props.not_shared")
        };
        Some(field(
            t!("props.network_sharing").into_owned(),
            div()
                .flex()
                .items_center()
                .gap(theme::s_8())
                .child(text_value("props-shared", text.into_owned()))
                .child(button(
                    "props-share",
                    t!("props.share"),
                    cx.listener(|this, _: &ClickEvent, window, _| this.share_on_network(window)),
                ))
                .into_any_element(),
            ROW_H + 4.,
        ))
    }

    pub(super) fn time_card(&self, cx: &mut Context<Self>) -> Option<(AnyElement, f32)> {
        let rows: Vec<CardRow> = self
            .info_rows()
            .into_iter()
            .filter(|r| r.time)
            .map(|r| {
                field(r.label.clone(), text_value(r.id, r.value.clone()), ROW_H)
                    .copyable(r.label, r.value, cx)
            })
            .collect();
        (!rows.is_empty()).then(|| card(Icon::Clock, t!("props.times").into_owned(), rows))
    }

    fn attribute_check(
        &self,
        id: &'static str,
        label: String,
        bit: u32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this = cx.entity().downgrade();
        check_row(id, label, self.attribute(bit), move |_, _, cx| {
            let _ = this.update(cx, |this, cx| this.toggle_attribute(bit, cx));
        })
    }

    /// The checksum as a labelled control at the right of the attributes strip, and
    /// whether the hex is shown (it then takes a line of its own under the check boxes:
    /// at the strip's full width it fits on one line, in a narrow window on two).
    fn checksum_field(
        &self,
        two_columns: bool,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, bool)> {
        self.single()
            .filter(|r| !r.entry.is_dir_like() && !r.entry.is_cloud_placeholder())?;
        // Calculate, Cancel and Copy take turns on one focus handle, so the keyboard stays on the
        // row as one replaces the other (#795).
        let focus = &self.hash_focus;
        let value: AnyElement = match &self.hash {
            HashState::Idle => button_on(
                "props-hash",
                t!("props.hash_calculate"),
                focus,
                cx.listener(|this, _: &ClickEvent, _, cx| this.start_hash(cx)),
            ),
            HashState::Running(percent) => div()
                .flex()
                .items_center()
                .gap(theme::s_12())
                .child(text_value("props-hash-progress", format!("{percent}%")))
                .child(link(
                    "props-hash-cancel",
                    t!("props.cancel").to_string(),
                    Some(focus),
                    cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_hash(cx)),
                ))
                .into_any_element(),
            HashState::Done(hex) => {
                let copy = hex.clone();
                let shown = if two_columns {
                    hex.clone()
                } else {
                    let (a, b) = hex.split_at(hex.len() / 2);
                    format!("{a}\n{b}")
                };
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_8())
                    .child(
                        div()
                            .id("props-hash-value")
                            .debug_selector(|| "props-hash-value".to_owned())
                            .a11y_row_text(hex.clone().into())
                            .min_w_0()
                            .text_size(theme::fs_12())
                            .text_color(theme::text())
                            .child(shown),
                    )
                    .child(button_on(
                        "props-hash-copy",
                        t!("props.hash_copy"),
                        focus,
                        cx.listener(move |this, _: &ClickEvent, _, _| {
                            this.copy_text(copy.clone());
                        }),
                    ))
                    .into_any_element()
            }
            HashState::Failed(error) => text_value("props-hash-error", error.clone()),
        };
        let field = mini_field("SHA-256".to_owned(), value);
        // The raw hex, as the Copy button copies it, not the lines it is drawn in.
        let field = match &self.hash {
            HashState::Done(hex) => copyable_element(field, "SHA-256".to_owned(), hex.clone(), cx),
            _ => field,
        };
        let done = matches!(self.hash, HashState::Done(_));
        Some((div().ml_auto().child(field).into_any_element(), done))
    }

    /// Attributes and security as a full-width strip under the two columns, not a card
    /// of its own in one of them: the check boxes in a row, the checksum at its right,
    /// wrapping under them when it is shown or the window is narrow. `two_columns` is the
    /// two-column window, where the strip has the whole width for the hex.
    pub(super) fn security_card(
        &self,
        two_columns: bool,
        cx: &mut Context<Self>,
    ) -> (AnyElement, f32) {
        let mut strip = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(theme::s_24())
            .gap_y(theme::s_8())
            .child(self.attribute_check(
                "props-readonly",
                t!("props.read_only").into_owned(),
                ATTR_READONLY,
                cx,
            ))
            .child(self.attribute_check(
                "props-hidden",
                t!("props.hidden").into_owned(),
                ATTR_HIDDEN,
                cx,
            ));
        if self.any_folder() && !self.is_drive() {
            let state = if self.recursive { Tri::On } else { Tri::Off };
            let this = cx.entity().downgrade();
            strip = strip.child(check_row(
                "props-recursive",
                t!("props.apply_inside").to_string(),
                state,
                move |want, _, cx| {
                    let _ = this.update(cx, |this, cx| {
                        this.recursive = want;
                        cx.notify();
                    });
                },
            ));
        }
        if self.loaded.as_ref().is_some_and(|l| l.blocked) {
            strip = strip.child(mini_field(
                t!("props.downloaded").into_owned(),
                button(
                    "props-unblock",
                    t!("props.unblock"),
                    // Unblock goes once done: the keyboard stays in the window (#795).
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        window.focus(&this.focus, cx);
                        this.unblock(cx);
                    }),
                ),
            ));
        }
        let checksum = self.checksum_field(two_columns, cx);
        let done = checksum.as_ref().is_some_and(|(_, done)| *done);
        if let Some((field, _)) = checksum {
            strip = strip.child(field);
        }
        // The shown hex wraps under the check boxes, so the strip is two rows then.
        let strip_h = if done { 2. * ROW_H } else { ROW_H };
        let mut rows = vec![wide(strip.into_any_element(), strip_h)];
        if let Some(e) = self.attr_error.as_ref() {
            rows.push(problem_text("props-attr-error", e));
        }
        if let Some(e) = self.unblock_error.as_ref() {
            rows.push(problem_text("props-unblock-error", e));
        }
        card(Icon::Settings, t!("props.attributes").into_owned(), rows)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one card: bar, legend and folder rows"
    )]
    /// Where the space goes. `full_width` is the card under the two columns (the usual
    /// place when there is a Times card): the legend then fits about four to a line and
    /// the biggest folders stand side by side in one row, so the card is a band like
    /// the attributes strip instead of a tall column of its own. In a column (several
    /// items, no Times card) and in a narrow window they stack as before.
    pub(super) fn space_card(&self, full_width: bool) -> Option<(AnyElement, f32)> {
        let Some(view) = self.space_view() else {
            return self.space_card_counting(full_width);
        };
        let total = view.total.max(1) as f32;
        let mut bar = div()
            .id("props-space-bar")
            .debug_selector(|| "props-space-bar".to_owned())
            .flex()
            .h(px(12.))
            .w_full()
            .rounded(theme::R_FULL)
            .bg(theme::wash_strong())
            .overflow_hidden();
        for (category, bytes) in &view.categories {
            bar = bar.child(
                div()
                    .h_full()
                    .w(relative(*bytes as f32 / total))
                    .bg(category_color(*category)),
            );
        }
        let mut legend = div()
            .flex()
            .flex_wrap()
            .gap_x(theme::s_16())
            .gap_y(theme::s_4());
        for (category, bytes) in &view.categories {
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_6())
                    .text_size(theme::fs_12())
                    .child(
                        div()
                            .size(theme::scaled_px(8.))
                            .flex_none()
                            .rounded(theme::R_FULL)
                            .bg(category_color(*category)),
                    )
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .child(category_name(*category)),
                    )
                    .child(div().text_color(theme::text()).child(format_size(*bytes))),
            );
        }
        let per_line = if full_width { 4 } else { 2 };
        let lines = view.categories.len().div_ceil(per_line).max(1) as f32;
        // The bar and its legend are one stop for the keyboard, read as the whole split: a screen
        // reader user can't see the bar, and nothing in it was reachable (#1843).
        let categories = view.categories.clone();
        let mut rows = vec![CardRow {
            element: div()
                .id("props-space-split")
                .a11y_lazy(gpui::Role::ListItem, move || {
                    let parts: Vec<String> = categories
                        .iter()
                        .map(|(category, bytes)| {
                            format!("{} {}", category_name(*category), format_size(*bytes))
                        })
                        .collect();
                    format!("{}: {}", t!("props.space"), parts.join(", "))
                })
                .key_stop()
                .px(theme::s_16())
                .py(theme::s_12())
                .flex()
                .flex_col()
                .gap(theme::s_8())
                .child(bar)
                .child(legend)
                .into_any_element(),
            height: 40. + lines * 20.,
        }];
        let biggest = view.largest.first().map_or(1, |(_, b)| (*b).max(1)) as f32;
        let mut folders: Vec<AnyElement> = Vec::new();
        for (ix, (name, bytes)) in view.largest.iter().enumerate() {
            // Each folder is a stop of its own, read as "name, size".
            let spoken = format!("{name}, {}", format_size(*bytes));
            folders.push(
                div()
                    .id(("props-space-folder", ix))
                    .a11y(gpui::Role::ListItem, spoken)
                    .key_stop()
                    .when(full_width, |d| d.flex_1().min_w_0())
                    .when(full_width && ix > 0, |d| {
                        d.border_l_1().border_color(theme::line())
                    })
                    .px(theme::s_16())
                    .py(theme::s_8())
                    .flex()
                    .flex_col()
                    .gap(theme::s_4())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme::s_8())
                            .text_size(theme::fs_13())
                            .child(
                                svg()
                                    .path(Icon::Folder.path())
                                    .size(theme::icon())
                                    .flex_none()
                                    .text_color(theme::text_muted()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(theme::text())
                                    .child(name.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(theme::text_muted())
                                    .child(format_size(*bytes)),
                            ),
                    )
                    .child(
                        div()
                            .h(px(3.))
                            .w_full()
                            .rounded(theme::R_FULL)
                            .bg(theme::wash())
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(*bytes as f32 / biggest))
                                    .rounded(theme::R_FULL)
                                    .bg(theme::signal()),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if full_width {
            if !folders.is_empty() {
                rows.push(CardRow {
                    element: div()
                        .flex()
                        .items_stretch()
                        .children(folders)
                        .into_any_element(),
                    height: 44.,
                });
            }
        } else {
            rows.extend(folders.into_iter().map(|element| CardRow {
                element,
                height: 44.,
            }));
        }
        Some(card(Icon::Sort, t!("props.space").into_owned(), rows))
    }

    /// The space card while nothing is counted yet (a drive's file table answers all at once):
    /// there from the start, an empty bar and the rows the folders will fill, so the window
    /// doesn't change its layout when the numbers come.
    fn space_card_counting(&self, full_width: bool) -> Option<(AnyElement, f32)> {
        if !self.any_folder() || !matches!(self.counting, Counting::Running) {
            return None;
        }
        let placeholder = |height: f32, width: f32| {
            div()
                .h(px(height))
                .w(relative(width))
                .rounded(theme::R_FULL)
                .bg(theme::wash())
        };
        let mut rows = vec![CardRow {
            element: div()
                .debug_selector(|| "props-space-counting".to_owned())
                .px(theme::s_16())
                .py(theme::s_12())
                .flex()
                .flex_col()
                .gap(theme::s_8())
                .child(
                    div()
                        .h(px(12.))
                        .w_full()
                        .rounded(theme::R_FULL)
                        .bg(theme::wash_strong()),
                )
                .child(
                    div()
                        .h(px(16.))
                        .text_size(theme::fs_12())
                        .text_color(theme::text_muted())
                        .child(t!("props.calculating").into_owned()),
                )
                // The legend's usual lines (`space_card`: 20 px each; fewer of them
                // at the full width).
                .child(placeholder(8., 0.7))
                .when(!full_width, |d| d.child(placeholder(8., 0.5)))
                .into_any_element(),
            height: if full_width {
                40. + 2. * 20.
            } else {
                40. + 3. * 20.
            },
        }];
        // The three biggest folders go here, side by side at the full width.
        let cells: Vec<AnyElement> = [0.6, 0.45, 0.3]
            .into_iter()
            .enumerate()
            .map(|(ix, width)| {
                div()
                    .when(full_width, |d| d.flex_1().min_w_0())
                    .when(full_width && ix > 0, |d| {
                        d.border_l_1().border_color(theme::line())
                    })
                    .px(theme::s_16())
                    .py(theme::s_8())
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(theme::s_8())
                    .h(px(44.))
                    .child(placeholder(8., width))
                    .child(placeholder(3., 1.))
                    .into_any_element()
            })
            .collect();
        if full_width {
            rows.push(CardRow {
                element: div().flex().children(cells).into_any_element(),
                height: 44.,
            });
        } else {
            rows.extend(cells.into_iter().map(|element| CardRow {
                element,
                height: 44.,
            }));
        }
        Some(card(Icon::Sort, t!("props.space").into_owned(), rows))
    }
}

impl Properties {
    /// The Details card, under the grid and as wide as it: the file's full details
    /// grouped as the system lists them, read-only. In a wide window (`two_columns`)
    /// the fields stand two to a row, so the card is about half as tall; a field whose
    /// value or name is long keeps a row of its own across the card, and a group
    /// heading always does. A narrow window keeps one field to a row. `None` when the
    /// item shown has no such card (several items, a folder, a drive, an archive, a
    /// shortcut, a cloud placeholder, a remote path).
    pub(super) fn details_card(
        &self,
        two_columns: bool,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, f32)> {
        let rows = match self.details.as_ref()? {
            DetailsState::Loading => vec![wide(
                div()
                    .id("props-details-loading")
                    .debug_selector(|| "props-details-loading".to_owned())
                    .a11y_row_text(t!("props.calculating").into_owned().into())
                    .text_size(theme::fs_13())
                    .text_color(theme::text_muted())
                    .child(t!("props.calculating").into_owned())
                    .into_any_element(),
                ROW_H,
            )],
            DetailsState::None => vec![wide(
                div()
                    .id("props-details-none")
                    .debug_selector(|| "props-details-none".to_owned())
                    .a11y_row_text(t!("props.details_none").into_owned().into())
                    .text_size(theme::fs_13())
                    .text_color(theme::text_muted())
                    .child(t!("props.details_none").into_owned())
                    .into_any_element(),
                ROW_H,
            )],
            DetailsState::Ready(groups) => {
                // One field, at the width it will be drawn: half the card when paired,
                // the whole card otherwise. The height is the height it is drawn at,
                // near enough to size the window: a long value (and a long name) wraps
                // to more lines.
                fn detail_field(
                    ix: usize,
                    name: &str,
                    value: &str,
                    paired: bool,
                    two_columns: bool,
                    cx: &mut Context<Properties>,
                ) -> CardRow {
                    let (value_chars, name_chars) = if paired { (26, 17) } else { (42, 24) };
                    let lines = (value.chars().count().div_ceil(value_chars))
                        .max(name.chars().count().div_ceil(name_chars))
                        .max(1);
                    let height = ROW_H + (lines - 1) as f32 * 18.;
                    let label_w = if two_columns {
                        DETAIL_CELL_LABEL_W
                    } else {
                        DETAIL_LABEL_W
                    };
                    let shown = div()
                        .id(("props-detail", ix))
                        .debug_selector(move || format!("props-detail-{ix}"))
                        .a11y_row_text(value.to_owned().into())
                        .min_w_0()
                        .text_size(theme::fs_13())
                        .text_color(theme::text())
                        .child(value.to_owned())
                        .into_any_element();
                    field_w(name.to_owned(), shown, height, label_w).copyable(
                        name.to_owned(),
                        value.to_owned(),
                        cx,
                    )
                }
                // Too long for half the card: it would wrap past two lines there and
                // leave the field beside it standing in blank.
                let long = |name: &str, value: &str| {
                    value.chars().count() > 52 || name.chars().count() > 34
                };
                let mut rows = Vec::new();
                let mut ix = 0usize;
                for group in groups {
                    if !group.name.is_empty() {
                        rows.push(CardRow {
                            element: div()
                                .px(theme::s_16())
                                .pt(theme::s_12())
                                .pb(theme::s_4())
                                .text_size(theme::fs_12())
                                .font_weight(theme::FW_STRONG)
                                .text_color(theme::text_muted())
                                .child(group.name.clone())
                                .into_any_element(),
                            height: 34.,
                        });
                    }
                    let mut at = 0;
                    while at < group.rows.len() {
                        let row = &group.rows[at];
                        let next = group.rows.get(at + 1);
                        if two_columns
                            && !long(&row.name, &row.value)
                            && next.is_some_and(|next| !long(&next.name, &next.value))
                        {
                            let next = next.expect("checked above");
                            let left = detail_field(ix, &row.name, &row.value, true, true, cx);
                            let right =
                                detail_field(ix + 1, &next.name, &next.value, true, true, cx);
                            let height = left.height.max(right.height);
                            rows.push(CardRow {
                                element: div()
                                    .flex()
                                    .items_stretch()
                                    .child(div().flex_1().min_w_0().child(left.element))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .border_l_1()
                                            .border_color(theme::line())
                                            .child(right.element),
                                    )
                                    .into_any_element(),
                                height,
                            });
                            ix += 2;
                            at += 2;
                        } else {
                            rows.push(detail_field(
                                ix,
                                &row.name,
                                &row.value,
                                false,
                                two_columns,
                                cx,
                            ));
                            ix += 1;
                            at += 1;
                        }
                    }
                }
                rows
            }
        };
        Some(card(Icon::ViewList, t!("props.details").into_owned(), rows))
    }

    /// Opens a field's right-click menu at `position` (window coordinates).
    pub(super) fn open_field_menu(
        &mut self,
        label: String,
        value: String,
        position: gpui::Point<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.field_menu = Some(FieldMenu {
            label,
            value,
            position,
            highlighted: None,
            popup: crate::popup::Single::new(),
        });
        cx.notify();
    }

    pub(super) fn close_field_menu(&mut self, cx: &mut Context<Self>) {
        if self.field_menu.take().is_some() {
            cx.notify();
        }
    }

    /// Copies the open menu's field: its value (0), its name (1), or both as
    /// `name: value` (2). Quiet when it works; a failure shows as the quick actions'
    /// failures do.
    fn copy_field(&mut self, which: usize, cx: &mut Context<Self>) {
        let Some(menu) = self.field_menu.take() else {
            return;
        };
        let text = match which {
            0 => menu.value,
            1 => menu.label,
            _ => format!("{}: {}", menu.label, menu.value),
        };
        self.copy_text(text);
        cx.notify();
    }

    /// The field menu takes the keyboard while it is open (the arrows, Enter and Esc
    /// are its), and gives it back to the window when it closes.
    pub(super) fn sync_field_menu_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.field_menu.is_some() {
            if !std::mem::replace(&mut self.menu_keys, true) {
                window.focus(&self.menu_focus, cx);
            }
        } else if std::mem::take(&mut self.menu_keys) && self.menu_focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
    }

    fn field_menu_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(menu) = self.field_menu.as_mut() {
            menu.highlighted = Some(match (menu.highlighted, forward) {
                (None, true) => 0,
                (None, false) => 2,
                (Some(row), true) => (row + 1) % 3,
                (Some(row), false) => (row + 2) % 3,
            });
            cx.notify();
        }
    }

    /// While the field menu is open, what has its keys in this window: the rows as a
    /// screen reader is told them, the highlighted one read as focused. Esc closes the
    /// menu only; the window's own Esc is behind it.
    pub(super) fn field_menu_keys(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::explorer::{MenuConfirm, MenuDismiss, MenuDown, MenuUp};
        let menu = self.field_menu.as_ref()?;
        let active = crate::a11y::active();
        let told: Vec<AnyElement> = if active {
            Self::field_menu_labels()
                .into_iter()
                .enumerate()
                .map(|(row, label)| {
                    div()
                        .id(("props-field-menu-a11y", row))
                        .a11y_menu_item(label, true, false, menu.highlighted == Some(row))
                        .into_any_element()
                })
                .collect()
        } else {
            Vec::new()
        };
        Some(
            div()
                .id("props-field-menu-keys")
                .role(gpui::Role::Menu)
                .children(told)
                .absolute()
                .size_0()
                .key_context("ContextMenu")
                .track_focus(&self.menu_focus)
                .on_action(cx.listener(|this, _: &MenuUp, _, cx| {
                    this.field_menu_step(false, cx);
                }))
                .on_action(cx.listener(|this, _: &MenuDown, _, cx| {
                    this.field_menu_step(true, cx);
                }))
                .on_action(cx.listener(|this, _: &MenuConfirm, _, cx| {
                    if let Some(which) = this.field_menu.as_ref().and_then(|m| m.highlighted) {
                        this.copy_field(which, cx);
                    } else {
                        this.close_field_menu(cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &MenuDismiss, _, cx| {
                    this.close_field_menu(cx);
                }))
                .into_any_element(),
        )
    }

    fn field_menu_labels() -> [String; 3] {
        [
            t!("props.copy_value").into_owned(),
            t!("props.copy_name").into_owned(),
            t!("props.copy_name_value").into_owned(),
        ]
    }

    /// The field menu, drawn in a window of its own (`popup.rs`); what stays here is
    /// the scrim that closes it on a click or a scroll elsewhere.
    pub(super) fn field_menu_scrim(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.field_menu.as_mut()?;
        let at = crate::popup::to_screen(window, menu.position);
        menu.popup.ensure(
            || crate::popup::Anchor::At(at.0, at.1),
            |this: &mut Self| this.field_menu.as_mut().map(|m| &mut m.popup),
            |this, _, _, cx| Some(this.field_menu_panel(cx)),
            |this, _, cx| this.close_field_menu(cx),
            window,
            cx,
        );
        let viewport = window.viewport_size();
        let scrim = deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("props-field-menu-scrim")
                    .w(viewport.width)
                    .h(viewport.height)
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.close_field_menu(cx);
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.close_field_menu(cx);
                        }),
                    )
                    .on_scroll(cx.listener(|this, _: &gpui::ScrollEvent, _, cx| {
                        this.close_field_menu(cx);
                    })),
            ),
        )
        .with_priority(2);
        Some(scrim.into_any_element())
    }

    /// The field menu's rows, drawn in its own window.
    fn field_menu_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let highlighted = self.field_menu.as_ref().and_then(|m| m.highlighted);
        let owner = self.field_menu.as_ref().and_then(|m| m.popup.owner());
        let selectors = ["props-copy-value", "props-copy-name", "props-copy-both"];
        let mut panel = div()
            .id("props-field-menu")
            .role(gpui::Role::Menu)
            .occlude()
            .min_w(theme::menu_min_w())
            .py(theme::menu_inset())
            .flex()
            .flex_col()
            .rounded(theme::r_12())
            .bg(theme::overlay())
            .shadow(theme::elev_menu())
            .ui_font()
            .text_size(theme::fs_14())
            .text_color(theme::text());
        for (which, (label, selector)) in Self::field_menu_labels()
            .into_iter()
            .zip(selectors)
            .enumerate()
        {
            panel = panel.child(
                MenuRow::new(selector, label)
                    .icon(Icon::Copy)
                    .highlighted(highlighted == Some(which))
                    .on_click(crate::popup::listener_in(
                        owner,
                        cx,
                        move |this, _: &ClickEvent, _, cx| this.copy_field(which, cx),
                    )),
            );
        }
        panel
            .with_animation(
                "props-field-menu-appear",
                crate::motion::menu_enter(),
                crate::motion::fade_in,
            )
            .into_any_element()
    }
}
