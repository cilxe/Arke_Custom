// Copyright (C) 2026 Koimsurai
// SPDX-License-Identifier: AGPL-3.0-only
// Additional terms under section 7 of the license: see NOTICE.

//! The standalone preview window (custom feature): Quick Look popped out into its
//! own window, one tab per item. While it is open, Space in a pane adds a tab here
//! instead of opening the in-window card; closing the window restores that.
//!
//! Each tab is a [`PreviewPane`] of its own, fed by its own event channel (the
//! reads' results are routed back to it here, as a pane routes them), so the tab
//! renders exactly what Quick Look renders: header, stage and footer.

use std::path::PathBuf;
use std::sync::Arc;

use arke_core::Entry;
use arke_ui::chrome::ChromeExt;
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable, KeyDownEvent,
    Render, Subscription, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowControlArea,
    WindowHandle, WindowOptions, div, prelude::*, px, size, svg,
};
use super::pane::{PreviewEvent, PreviewPane, PreviewProps};
use super::{PageTurn, PreviewIcon};
use crate::assets::Icon;
use crate::explorer::{AppEvent, Services, spawn_thread};
use crate::theme;

/// The open preview window, if any: its entity and handle (to bring it forward).
struct OpenWindow(Option<(WeakEntity<PreviewWindow>, WindowHandle<PreviewWindow>)>);

impl gpui::Global for OpenWindow {}

fn open_window(cx: &App) -> Option<(WeakEntity<PreviewWindow>, WindowHandle<PreviewWindow>)> {
    let (weak, handle) = cx.try_global::<OpenWindow>()?.0.clone()?;
    weak.upgrade()?;
    Some((weak, handle))
}

/// Whether the standalone preview window is open (Space then adds tabs there).
pub(in crate::explorer) fn is_open(cx: &App) -> bool {
    open_window(cx).is_some()
}

/// Shows `path` in the standalone preview window: a new tab, or the tab it
/// already has; the window is opened first when it isn't. `false` when the
/// window could not be opened (the caller falls back to in-window Quick Look).
pub(in crate::explorer) fn open_or_add(
    services: Services,
    path: PathBuf,
    entry: Entry,
    cx: &mut App,
) -> bool {
    if let Some((weak, handle)) = open_window(cx) {
        let added = weak
            .update(cx, |this, cx| this.add_tab(path.clone(), entry.clone(), cx))
            .is_ok();
        if added {
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            return true;
        }
    }
    let title = t!("preview.window_title").into_owned();
    let source = cx.active_window().and_then(|handle| {
        handle
            .update(cx, |_, window, cx| {
                (
                    window.bounds(),
                    window.display(cx).map(|d| d.id()),
                )
            })
            .ok()
    });
    let bounds = source.as_ref().map_or_else(
        || Bounds::centered(None, size(px(960.), px(720.)), cx),
        |(source, _)| {
            let w = (source.size.width * 0.72).clamp(px(560.), px(1280.));
            let h = (source.size.height * 0.8).clamp(px(420.), px(960.));
            Bounds::new(
                gpui::point(
                    source.origin.x + (source.size.width - w) / 2.,
                    source.origin.y + (source.size.height - h) / 2.,
                ),
                size(w, h),
            )
        },
    );
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            display_id: source.and_then(|(_, display)| display),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_decorations: Some(crate::chrome::DECORATIONS),
            focus: true,
            app_id: crate::app_windows::window_app_id(),
            window_min_size: Some(size(px(480.), px(360.))),
            window_background: if theme::mica() {
                gpui::WindowBackgroundAppearance::MicaBackdrop
            } else {
                gpui::WindowBackgroundAppearance::Opaque
            },
            ..Default::default()
        },
        move |window, cx| {
            if let Some(hwnd) = crate::shell::window_ref(window) {
                crate::platform::sys::label_app_window(hwnd);
            }
            cx.new(|cx| PreviewWindow::new(services, path, entry, window, cx))
        },
    );
    match opened {
        Ok(handle) => {
            let weak = handle
                .update(cx, |_, _, cx| cx.entity().downgrade())
                .ok();
            if let Some(weak) = weak {
                cx.set_global(OpenWindow(Some((weak, handle))));
            }
            true
        }
        Err(err) => {
            log::error!("cannot open the preview window: {err:#}");
            false
        }
    }
}

/// One tab: the item and the preview showing it.
struct Tab {
    path: PathBuf,
    name: String,
    pane: Entity<PreviewPane>,
    _events: Subscription,
    _reads: gpui::Task<()>,
}

/// The standalone preview window: a tab strip over the active tab's preview.
pub(crate) struct PreviewWindow {
    services: Services,
    tabs: Vec<Tab>,
    active: usize,
    focus: FocusHandle,
}

impl PreviewWindow {
    fn new(
        services: Services,
        path: PathBuf,
        entry: Entry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            services,
            tabs: Vec::new(),
            active: 0,
            focus,
        };
        this.add_tab(path, entry, cx);
        this
    }

    /// Adds a tab for `path` (or switches to the one it has) and makes it active.
    fn add_tab(&mut self, path: PathBuf, entry: Entry, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.iter().position(|tab| tab.path == path) {
            self.active = ix;
            cx.notify();
            return;
        }
        let (tx, rx) = flume::unbounded::<AppEvent>();
        let pane = cx.new(|cx| PreviewPane::new(self.services.clone(), tx, cx));
        // The reads' results come back on this tab's own channel, routed to its
        // preview as a pane routes them (`Explorer::preview_result`).
        let reads = {
            let pane = pane.clone();
            cx.spawn(async move |_, cx| {
                while let Ok(event) = rx.recv_async().await {
                    let _ = pane.update(cx, |p, cx| route_read(p, event, cx));
                }
            })
        };
        let events = cx.subscribe(&pane, |this, pane, event: &PreviewEvent, cx| {
            this.on_pane_event(&pane, event, cx);
        });
        pane.update(cx, |p, cx| {
            p.set_props(window_props(), cx);
            p.show(path.clone(), entry.clone(), cx);
        });
        self.tabs.push(Tab {
            name: entry.name.to_string(),
            path,
            pane,
            _events: events,
            _reads: reads,
        });
        self.active = self.tabs.len() - 1;
        cx.notify();
    }

    /// Closes tab `ix`; the last one closing closes the window.
    fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.tabs.remove(ix);
        if self.tabs.is_empty() {
            window.remove_window();
            return;
        }
        self.active = self.active.min(self.tabs.len() - 1);
        cx.notify();
    }

    /// What a tab's preview asks for. There is no list behind this window, so
    /// opening hands the item to the shell, and Close closes the tab.
    fn on_pane_event(
        &mut self,
        pane: &Entity<PreviewPane>,
        event: &PreviewEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            PreviewEvent::Open { path, .. } | PreviewEvent::EnterSelecting { dir: path, .. } => {
                let shell = Arc::clone(&self.services.shell);
                let path = path.clone();
                spawn_thread("preview-window-open", move || {
                    if let Err(err) = shell.open(&path, None) {
                        log::info!("preview window: cannot open {}: {err}", path.display());
                    }
                });
            }
            PreviewEvent::OpenWith(path) => {
                let shell = Arc::clone(&self.services.shell);
                let path = path.clone();
                spawn_thread("preview-window-open-with", move || {
                    if let Err(err) = shell.choose_app(&path, None) {
                        log::info!("preview window: open with {}: {err}", path.display());
                    }
                });
            }
            PreviewEvent::CopyPath { path, .. } => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                    path.to_string_lossy().into_owned(),
                ));
            }
            PreviewEvent::Properties { path, is_dir } => {
                crate::properties::open(
                    self.services.clone(),
                    vec![(path.clone(), *is_dir)],
                    cx,
                );
            }
            PreviewEvent::CloseLook => {
                if let Some(ix) = self.tabs.iter().position(|tab| &tab.pane == pane) {
                    // The window itself is only reachable while drawing; close on
                    // the next frame through the active window handle.
                    let weak = cx.entity().downgrade();
                    cx.defer(move |cx| {
                        if let Some((_, handle)) = open_window(cx) {
                            let _ = handle.update(cx, |this, window, cx| {
                                let _ = weak;
                                this.close_tab(ix, window, cx);
                            });
                        }
                    });
                }
            }
            // No list to step through, no archive password prompt, no text menu
            // and no pop-out from inside the window.
            PreviewEvent::Step { .. }
            | PreviewEvent::GivePassword(_)
            | PreviewEvent::Pressed
            | PreviewEvent::SplitMoved
            | PreviewEvent::TextMenu { .. }
            | PreviewEvent::PopOut => {}
        }
    }

    /// Keys in the preview window: Esc/Ctrl+W close the tab, Ctrl+Tab cycles,
    /// arrows turn PDF pages / seek, K/F drive video, Ctrl+C copies selected
    /// text, Ctrl+=/- zoom — as in Quick Look.
    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let pane = tab.pane.clone();
        match key {
            "escape" => {
                if pane.update(cx, |p, cx| p.video_leave_fullscreen(cx)) {
                    return;
                }
                self.close_tab(self.active, window, cx);
            }
            "w" if mods.control => self.close_tab(self.active, window, cx),
            "tab" if mods.control => {
                let n = self.tabs.len();
                if n > 1 {
                    self.active = if mods.shift {
                        (self.active + n - 1) % n
                    } else {
                        (self.active + 1) % n
                    };
                    cx.notify();
                }
            }
            "left" | "right" => {
                let forward = key == "right";
                let seeked = pane.update(cx, |p, cx| {
                    p.video_seek_by(
                        if forward {
                            super::SEEK_STEP
                        } else {
                            -super::SEEK_STEP
                        },
                        cx,
                    )
                });
                if !seeked {
                    pane.update(cx, |p, cx| {
                        p.turn_pdf_page(
                            if forward { PageTurn::Next } else { PageTurn::Prev },
                            cx,
                        );
                    });
                }
            }
            "pageup" | "pagedown" | "home" | "end" => {
                let turn = match key {
                    "pageup" => PageTurn::Prev,
                    "pagedown" => PageTurn::Next,
                    "home" => PageTurn::First,
                    _ => PageTurn::Last,
                };
                pane.update(cx, |p, cx| {
                    p.turn_pdf_page(turn, cx);
                });
            }
            "k" => {
                pane.update(cx, |p, cx| {
                    p.video_toggle_play(cx);
                });
            }
            "f" => {
                pane.update(cx, |p, cx| {
                    p.video_toggle_fullscreen(cx);
                });
            }
            "c" if mods.control => {
                pane.update(cx, |p, _| {
                    p.copy_text();
                });
            }
            "=" | "+" if mods.control => {
                pane.update(cx, |p, cx| p.look_zoom_key(Some(1), window, cx));
            }
            "-" if mods.control => {
                pane.update(cx, |p, cx| p.look_zoom_key(Some(-1), window, cx));
            }
            "0" if mods.control => {
                pane.update(cx, |p, cx| p.look_zoom_key(None, window, cx));
            }
            _ => {}
        }
    }

    /// The tab strip: the tabs, the window's drag area and its buttons.
    fn tab_strip(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex_none()
            .h(theme::h_bar())
            .flex()
            .items_center()
            .gap(theme::s_4())
            .pl(theme::s_8())
            .pr(theme::s_8())
            .children(self.tabs.iter().enumerate().map(|(ix, tab)| {
                let active = ix == self.active;
                div()
                    .id(("preview-tab", ix))
                    .flex()
                    .items_center()
                    .gap(theme::s_4())
                    .h(theme::h_ctl())
                    .px(theme::s_8())
                    .rounded(theme::r_8())
                    .when(active, |d| d.bg(theme::wash_strong()))
                    .hover(|s| s.bg(theme::wash()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.active = ix;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .max_w(theme::scaled_px(180.))
                            .truncate()
                            .text_size(theme::fs_13())
                            .when(active, |d| d.font_weight(theme::FW_STRONG))
                            .child(tab.name.clone()),
                    )
                    .child(
                        div()
                            .id(("preview-tab-close", ix))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(theme::s_16())
                            .rounded(theme::R_FULL)
                            .hover(|s| s.bg(theme::wash_strong()))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.close_tab(ix, window, cx);
                            }))
                            .child(
                                svg()
                                    .path(Icon::Close.path())
                                    .size(theme::scaled_px(10.))
                                    .text_color(theme::text_muted()),
                            ),
                    )
            }))
            .child(
                div()
                    .id("preview-window-drag")
                    .caption_area(WindowControlArea::Drag)
                    .flex_1()
                    .h_full(),
            )
            .child(crate::explorer::caption_buttons(window))
            .into_any_element()
    }
}

impl Focusable for PreviewWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PreviewWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::a11y::sync(window);
        crate::redraw::drawing(cx.entity_id());
        let viewport = window.viewport_size();
        let content = gpui::size(
            viewport.width,
            (viewport.height - theme::h_bar()).max(px(1.)),
        );
        let active = self.tabs.get(self.active).map(|tab| tab.pane.clone());
        if let Some(pane) = &active {
            // Keep the tab's idea of its stage current with the window's size.
            pane.update(cx, |p, cx| {
                let mut props = window_props();
                props.screen = (content, window.scale_factor());
                p.set_props(props, cx);
                p.sync_video(window, cx);
            });
        }
        div()
            .id("preview-window")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::overlay())
            .text_color(theme::text())
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                this.on_key(e, window, cx);
            }))
            .child(self.tab_strip(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .children(active.map(|pane| {
                        pane.update(cx, |p, cx| p.render_look_window(window, cx))
                    })),
            )
    }
}

/// The props a tab's preview draws from: Quick Look open, in the window.
fn window_props() -> PreviewProps {
    PreviewProps {
        look_open: true,
        look_top: px(0.),
        in_window: true,
        icon: PreviewIcon::default(),
        ..PreviewProps::default()
    }
}

/// A read's result, handed to the tab's preview (as `Explorer::preview_result`).
fn route_read(pane: &mut PreviewPane, event: AppEvent, cx: &mut Context<PreviewPane>) {
    match event {
        AppEvent::Preview { generation, data } => pane.handle_preview(generation, data, cx),
        AppEvent::PreviewUnpacked { generation, copy } => pane.unpacked(generation, copy),
        AppEvent::PanePdfPage(page) => pane.handle_pane_pdf_page(page, cx),
        AppEvent::PreviewText { generation, update } => {
            pane.handle_preview_text(generation, update, cx);
        }
        AppEvent::PreviewCreated {
            generation,
            created,
        } => pane.handle_preview_created(generation, created, cx),
        AppEvent::PreviewMedia {
            generation,
            details,
        } => pane.handle_preview_media(generation, details, cx),
        AppEvent::PreviewVersion { generation, info } => {
            pane.handle_preview_version(generation, info, cx);
        }
        AppEvent::PreviewProgram {
            generation,
            program,
        } => pane.handle_preview_program(generation, program, cx),
        AppEvent::PreviewPicture {
            generation,
            src,
            image,
        } => pane.handle_preview_picture(generation, src, image, cx),
        AppEvent::PreviewMarkdown { generation, page } => {
            pane.handle_preview_markdown(generation, page, cx);
        }
        AppEvent::ZoomImage { generation, image } => {
            pane.handle_zoom_image(generation, image, cx);
        }
        AppEvent::ZoomSvg {
            generation,
            parsed,
            sharp,
        } => {
            pane.handle_zoom_svg(generation, parsed, sharp, cx);
        }
        AppEvent::PreviewFolderTotal { generation, total } => {
            pane.handle_folder_total(generation, total, cx);
        }
        _ => {}
    }
}
