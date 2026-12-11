//! Review conflicts one at a time, collecting decisions for the same guarded transfer as the list.

use super::{Ask, Choice, Conflict, Dialog, Explorer, Side};
use crate::a11y::A11yExt as _;
use crate::components::{Button, ButtonVariant};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;
use arke_core::format::{format_count, format_size};
use gpui::{
    AnyElement, ClickEvent, Context, Entity, KeyDownEvent, Modifiers, Subscription, Window,
    anchored, deferred, div, point, prelude::*, px,
};
use rust_i18n::t;
use std::{cell::Cell, path::Path, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Replace,
    RenameNew,
    RenameOld,
    KeepNewer,
    Skip,
    SkipIdentical,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Replace,
    Skip,
}

type OptionRow = (Command, bool);
impl Menu {
    fn rows(self) -> &'static [OptionRow] {
        use Command::*;
        match self {
            Self::Replace => &[
                (Replace, false),
                (Replace, true),
                (RenameNew, false),
                (RenameNew, true),
                (RenameOld, false),
                (RenameOld, true),
                (KeepNewer, false),
                (KeepNewer, true),
            ],
            Self::Skip => &[(Skip, false), (Skip, true), (SkipIdentical, true)],
        }
    }

    fn shortcut(self, m: Modifiers) -> OptionRow {
        use Command::*;
        match self {
            Self::Skip if m.control => (SkipIdentical, true),
            Self::Skip => (Skip, m.shift),
            Self::Replace if m.alt && (m.control || m.shift) => (RenameOld, m.shift),
            Self::Replace if m.control => (RenameNew, m.shift),
            Self::Replace => (Replace, m.shift),
        }
    }
}

impl Command {
    fn label(self, all: bool) -> String {
        match (self, all) {
            (Self::Replace, false) => t!("conflict.replace"),
            (Self::Replace, true) => t!("conflict.all_replace"),
            (Self::RenameNew, false) => t!("conflict.rename_new"),
            (Self::RenameNew, true) => t!("conflict.rename_new_all"),
            (Self::RenameOld, false) => t!("conflict.rename_old"),
            (Self::RenameOld, true) => t!("conflict.rename_old_all"),
            (Self::KeepNewer, false) => t!("conflict.keep_newer"),
            (Self::KeepNewer, true) => t!("conflict.keep_newer_all"),
            (Self::Skip, false) => t!("conflict.skip"),
            (Self::Skip, true) => t!("conflict.all_skip"),
            (Self::SkipIdentical, _) => t!("conflict.skip_identical"),
        }
        .into_owned()
    }

    fn choice(self, c: &Conflict) -> Option<Choice> {
        match self {
            Self::Replace => c.replaceable.then_some(Choice::Replace),
            Self::RenameNew => Some(Choice::KeepBoth),
            Self::RenameOld => c
                .allows(&Choice::RenameExisting)
                .then_some(Choice::RenameExisting),
            Self::KeepNewer if c.comparable_files() && c.incoming.modified.is_some() => {
                Some(if c.incoming_newer() == Some(true) {
                    Choice::Replace
                } else {
                    Choice::Skip
                })
            }
            Self::Skip => Some(Choice::Skip),
            Self::SkipIdentical
                if c.comparable_files()
                    && c.incoming.size == c.existing.size
                    && c.incoming.modified == c.existing.modified =>
            {
                Some(Choice::Skip)
            }
            _ => None,
        }
    }
}

pub(super) struct Review {
    resolved: Vec<bool>,
    input: Entity<TextInput>,
    _subscription: Subscription,
    menu: Option<(Menu, usize)>,
}

fn name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

impl Review {
    pub(super) fn new(ask: &Ask, window: &mut Window, cx: &mut Context<Explorer>) -> Self {
        let input = cx.new(|cx| {
            let mut input = TextInput::new(t!("conflict.new_file").into_owned(), cx).key_stop();
            input.set_max_len(arke_core::path::NAME_MAX);
            input.set_text(name(&ask.scan.conflicts[0].source), cx);
            input
        });
        let subscription =
            cx.subscribe_in(&input, window, |this, _, event, window, cx| match event {
                InputEvent::Changed => cx.notify(),
                InputEvent::Confirm => this.review_choice(Command::Replace, false, window, cx),
                InputEvent::Cancel => this.answer_conflicts(None, window, cx),
            });
        Self {
            resolved: vec![false; ask.scan.conflicts.len()],
            input,
            _subscription: subscription,
            menu: None,
        }
    }
}

impl Explorer {
    fn review_choice(
        &mut self,
        command: Command,
        all: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.confirm_dialog.conflicts.open.as_mut() else {
            return;
        };
        let Some(review) = &mut open.individual else {
            return;
        };
        let current = &open.ask.scan.conflicts[open.cursor];
        let entered = review.input.read(cx).text();
        let custom = command == Command::Replace && !all && entered != name(&current.source);
        if custom {
            if !open
                .ask
                .scan
                .name_available(open.cursor, entered, &open.choices)
            {
                return;
            }
            open.choices[open.cursor] = Choice::Named(entered.to_owned());
            review.resolved[open.cursor] = true;
        } else {
            if command.choice(current).is_none() {
                return;
            }
            for (ix, c) in open.ask.scan.conflicts.iter().enumerate().skip(open.cursor) {
                if !review.resolved[ix]
                    && let Some(choice) = command.choice(c)
                {
                    open.choices[ix] = choice;
                    review.resolved[ix] = true;
                }
                if !all {
                    break;
                }
            }
        }
        review.menu = None;
        if let Some(ix) = review.resolved.iter().position(|done| !done) {
            open.cursor = ix;
            review.input.update(cx, |i, cx| {
                i.set_text(name(&open.ask.scan.conflicts[ix].source), cx)
            });
            window.focus(&open.focus, cx);
            cx.notify();
        } else {
            let answers = open.choices.clone();
            self.answer_conflicts(Some(answers), window, cx);
        }
    }

    fn review_keys(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.confirm_dialog.conflicts.open.as_mut() else {
            return;
        };
        let Some(review) = &mut open.individual else {
            return;
        };
        let key = e.keystroke.key.as_str();
        if let Some((menu, ix)) = review.menu {
            let rows = menu.rows();
            match key {
                "up" | "down" | "home" | "end" => {
                    let next = match key {
                        "up" => (ix + rows.len() - 1) % rows.len(),
                        "down" => (ix + 1) % rows.len(),
                        "home" => 0,
                        _ => rows.len() - 1,
                    };
                    review.menu = Some((menu, next));
                    cx.notify();
                }
                "enter" | "space" => {
                    let (cmd, all) = rows[ix];
                    self.review_choice(cmd, all, window, cx);
                }
                "escape" | "tab" => {
                    review.menu = None;
                    cx.notify();
                }
                _ => return,
            }
        } else if key == "escape" {
            self.answer_conflicts(None, window, cx);
        } else if key == "enter" && open.focus.is_focused(window) {
            self.review_choice(Command::Replace, false, window, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
    }

    fn review_buttons(
        &self,
        menu: Menu,
        open: &Dialog,
        review: &Review,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let replace = menu == Menu::Replace;
        let id = if replace {
            "review-replace"
        } else {
            "review-skip"
        };
        let arrow_id = if replace {
            "review-replace-menu"
        } else {
            "review-skip-menu"
        };
        let c = &open.ask.scan.conflicts[open.cursor];
        let entered = review.input.read(cx).text();
        let edited = replace && entered != name(&c.source);
        let enabled = |cmd: Command, all: bool| {
            (cmd == Command::Replace
                && !all
                && edited
                && open
                    .ask
                    .scan
                    .name_available(open.cursor, entered, &open.choices))
                || ((!edited || cmd != Command::Replace || all) && cmd.choice(c).is_some())
        };
        let (cmd, _) = menu.shortcut(Modifiers::default());
        let label = if edited {
            t!("conflict.use_name").into_owned()
        } else {
            cmd.label(false)
        };
        let mut group = div()
            .relative()
            .flex()
            .child(
                Button::new(id, label)
                    .key_stop()
                    .rounded_r(px(0.))
                    .border_r(px(0.))
                    .disabled(!enabled(cmd, false))
                    .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                        let (cmd, all) = menu.shortcut(e.modifiers());
                        this.review_choice(cmd, all, window, cx);
                    })),
            )
            .child(
                Button::new(arrow_id, "▾")
                    .key_stop()
                    .rounded_l(px(0.))
                    .px(theme::s_6())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(open) = this.confirm_dialog.conflicts.open.as_mut()
                            && let Some(r) = &mut open.individual
                        {
                            r.menu = if r.menu.is_some_and(|(m, _)| m == menu) {
                                None
                            } else {
                                Some((menu, 0))
                            };
                            window.focus(&open.focus, cx);
                            cx.notify();
                        }
                    }))
                    .into_div()
                    .aria_label(
                        if replace {
                            t!("conflict.replace_options")
                        } else {
                            t!("conflict.skip_options")
                        }
                        .into_owned(),
                    ),
            );
        if let Some((_, at)) = review.menu.filter(|(m, _)| *m == menu) {
            // The arrow toggles its own menu on click. Leave a press there for it to handle.
            let arrow_bounds = Rc::new(Cell::new(None::<gpui::Bounds<gpui::Pixels>>));
            let measured = Rc::clone(&arrow_bounds);
            group = group.on_children_prepainted(move |bounds, _, _| {
                measured.set(bounds.get(1).copied());
            });
            let popup = div()
                .id(arrow_id.to_owned() + "-options")
                .occlude()
                .on_mouse_down_out(cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    if !arrow_bounds.get().is_some_and(|b| b.contains(&e.position))
                        && let Some(open) = &mut this.confirm_dialog.conflicts.open
                        && let Some(review) = &mut open.individual
                    {
                        review.menu = None;
                        cx.notify();
                    }
                }))
                .absolute()
                .bottom_full()
                .right_0()
                .mb(theme::s_4())
                .min_w(theme::scaled_px(190.))
                .max_h(theme::scaled_px(280.))
                .overflow_y_scroll()
                .p(theme::s_4())
                .bg(theme::surface())
                .border_1()
                .border_color(theme::line())
                .rounded(theme::r_8())
                .shadow_md()
                .children(
                    menu.rows()
                        .iter()
                        .copied()
                        .enumerate()
                        .map(|(ix, (cmd, all))| {
                            let enabled = enabled(cmd, all);
                            let label = cmd.label(all);
                            div()
                                .id(("review-option", ix))
                                .debug_selector(move || format!("review-option-{ix}"))
                                .a11y_menu_item(label.clone(), enabled, false, ix == at)
                                .px(theme::s_8())
                                .py(theme::s_4())
                                .rounded(theme::r_4())
                                .when(ix == at, |d| d.bg(theme::selection()))
                                .when(!enabled, |d| d.text_color(theme::text_disabled()))
                                .when(enabled, |d| {
                                    d.cursor_pointer().hover(|s| s.bg(theme::wash())).on_click(
                                        cx.listener(move |this, _, window, cx| {
                                            this.review_choice(cmd, all, window, cx)
                                        }),
                                    )
                                })
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(theme::s_12())
                                .child(label)
                                .when_some(
                                    match (cmd, all) {
                                        (Command::Replace | Command::Skip, true) => Some("Shift"),
                                        (Command::RenameNew, false)
                                        | (Command::SkipIdentical, _) => Some("Ctrl"),
                                        (Command::RenameNew, true) => Some("Ctrl+Shift"),
                                        (Command::RenameOld, false) => Some("Ctrl+Alt"),
                                        (Command::RenameOld, true) => Some("Alt+Shift"),
                                        _ => None,
                                    },
                                    |d, hint| {
                                        d.child(
                                            div()
                                                .text_color(theme::text_muted())
                                                .text_size(theme::fs_12())
                                                .child(hint),
                                        )
                                    },
                                )
                        }),
                );
            group = group.child(deferred(popup).with_priority(3));
        }
        group.into_any_element()
    }

    pub(super) fn render_individual(
        &self,
        open: &Dialog,
        review: &Review,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = &open.ask.scan.conflicts[open.cursor];
        let header = t!(
            "conflict.review_progress",
            current = format_count(open.cursor + 1),
            total = format_count(open.choices.len())
        )
        .into_owned();
        let panel = |incoming: bool, side: &Side, path: &Path| {
            let file_name = name(path);
            let entered = review.input.read(cx).text();
            let invalid = incoming
                && entered != file_name
                && !open
                    .ask
                    .scan
                    .name_available(open.cursor, entered, &open.choices);
            let newer = c.incoming_newer() == Some(incoming);
            let entry = arke_core::Entry::new(
                file_name.clone(),
                if side.is_dir {
                    arke_core::EntryKind::Dir
                } else {
                    arke_core::EntryKind::File
                },
                side.size,
                side.modified,
                0,
            );
            let mut facts = vec![arke_core::format::type_label(&entry)];
            if !side.is_dir {
                facts.push(
                    t!(
                        "props.bytes",
                        size = format_size(side.size),
                        bytes = format_count(side.size as usize)
                    )
                    .into_owned(),
                );
            }
            facts.push(side.modified.map_or_else(
                || "—".into(),
                |t| self.services.shell.format_time_seconds(t),
            ));
            div()
                .w_full()
                .min_w_0()
                .flex_none()
                .flex()
                .flex_col()
                .gap(theme::s_2())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(theme::s_8())
                        .child(super::super::kind_icon(
                            arke_core::filetype::file_kind(&entry),
                            theme::icon(),
                        ))
                        .child(
                            div().flex_none().text_color(theme::text_muted()).child(
                                if incoming {
                                    t!("conflict.new_file")
                                } else {
                                    t!("conflict.old_file")
                                }
                                .into_owned(),
                            ),
                        )
                        .child(if incoming {
                            div()
                                .id("review-name")
                                .debug_selector(|| "review-name".to_owned())
                                .flex_1()
                                .min_w_0()
                                .px(theme::s_6())
                                .py(theme::s_2())
                                .border_1()
                                .border_color(if invalid {
                                    theme::signal()
                                } else {
                                    theme::line()
                                })
                                .rounded(theme::r_4())
                                .child(review.input.clone())
                                .into_any_element()
                        } else {
                            div()
                                .min_w_0()
                                .font_weight(theme::FW_STRONG)
                                .child(file_name)
                                .into_any_element()
                        }),
                )
                .when(invalid, |d| {
                    d.child(
                        div()
                            .text_color(theme::signal())
                            .child(t!("conflict.name_unavailable").into_owned()),
                    )
                })
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(theme::s_6())
                        .text_size(theme::fs_12())
                        .child(div().min_w_0().child(facts.join("  ·  ")))
                        .when(newer, |d| {
                            d.child(
                                div()
                                    .text_color(theme::signal())
                                    .child(t!("conflict.newer").into_owned()),
                            )
                        }),
                )
                .when_some(path.parent(), |d, parent| {
                    d.child(
                        div()
                            .text_size(theme::fs_12())
                            .text_color(theme::text_muted())
                            .child(arke_core::path::display_slashes(parent)),
                    )
                })
        };
        let viewport = window.viewport_size();
        let dialog = crate::components::Dialog::new(
            "individual-conflict-dialog",
            t!("conflict.review_title").into_owned(),
        )
        .viewport(viewport)
        .focus_scope(&open.focus)
        .capture_key_down(cx.listener(Self::review_keys))
        .w(theme::scaled_px(488.))
        .p(theme::s_16())
        .gap(theme::s_8())
        .max_w(viewport.width - theme::s_16())
        .max_h(viewport.height - theme::s_16())
        .message(header)
        .child(
            div()
                .id("review-details")
                .min_h_0()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(theme::s_8())
                .child(panel(false, &c.existing, &c.target))
                .child(div().w_full().border_t_1().border_color(theme::line()))
                .child(panel(true, &c.incoming, &c.source)),
        )
        .buttons(
            div()
                .flex()
                .flex_none()
                .justify_end()
                .items_center()
                .gap(theme::s_8())
                .child(self.review_buttons(Menu::Replace, open, review, cx))
                .child(self.review_buttons(Menu::Skip, open, review, cx))
                .child(
                    Button::new("review-cancel", t!("conflict.abort").into_owned())
                        .variant(ButtonVariant::Standard)
                        .key_stop()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.answer_conflicts(None, window, cx)
                        })),
                ),
        );
        deferred(anchored().position(point(px(0.), px(0.))).child(dialog))
            .with_priority(2)
            .into_any_element()
    }
}
