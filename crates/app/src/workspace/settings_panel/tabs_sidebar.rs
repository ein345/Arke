//! Settings › Tabs and windows › Tabs, and Sidebar and Home: where the tabs go and what opening
//! and closing them does, and how the sidebar behaves. Which of its sections show, and in what
//! order, is arranged in the sidebar itself (`layout.rs`, R-10). The Recycle Bin among the
//! favorites is also changed from the sidebar's own menus (#308); this is a second place for the
//! same setting. Home follows the sidebar: it hides the favorites and the network when the
//! sidebar does (#539, #584).

use std::borrow::Cow;

use gpui::{AnyElement, Context, Entity, Focusable as _, Subscription, Window, prelude::*};
use rust_i18n::t;

use super::rows::{card, choice, switch};
use super::{Page, SettingsPanel};
use crate::assets::Icon;
use crate::settings::{
    DEFAULT_TAB_MAX_WIDTH, DEFAULT_TAB_WIDTH, LastTabAction, NewTabAction, Settings, SettingsStore,
    TAB_WIDTH_RANGE, TabLayout, TabWidthMode,
};
use crate::text_input::{InputEvent, TextInput};

pub(super) fn width_options() -> [(TabWidthMode, Cow<'static, str>); 3] {
    [
        (TabWidthMode::Default, t!("settings.tab_width_default")),
        (TabWidthMode::Uniform, t!("settings.tab_width_uniform")),
        (TabWidthMode::Automatic, t!("settings.tab_width_auto")),
    ]
}

pub(super) fn width_mode(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabsTop,
        t!("settings.tab_width_mode"),
        None,
        choice(
            "tab-width-mode",
            &width_options(),
            p.s.tab_width_mode,
            |s, v| s.tab_width_mode = v,
            p.ui,
        ),
    )
}

pub(super) fn width_value(p: &Page<'_>, cx: &mut Context<SettingsPanel>) -> AnyElement {
    let (label, input) = if p.s.tab_width_mode == TabWidthMode::Automatic {
        (t!("settings.tab_max_width"), &p.panel.tab_max_width_input)
    } else {
        (t!("settings.tab_width"), &p.panel.tab_width_input)
    };
    card(
        Icon::TabsTop,
        label,
        None,
        crate::components::field(input, p.window, cx)
            .debug_selector(|| "tab-width-input".to_owned())
            .w(crate::theme::scaled_px(96.))
            .into_any_element(),
    )
}

impl SettingsPanel {
    pub(super) fn width_input(
        maximum: bool,
        settings: &Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
        subscriptions: &mut Vec<Subscription>,
    ) -> Entity<TextInput> {
        let default = if maximum {
            DEFAULT_TAB_MAX_WIDTH
        } else {
            DEFAULT_TAB_WIDTH
        };
        let value = move |s: &Settings| {
            if maximum {
                s.tab_max_width
            } else {
                s.tab_width
            }
        };
        let input = cx.new(|cx| {
            let mut input = TextInput::new(default.to_string(), cx).key_stop();
            input.set_text(value(settings).to_string(), cx);
            input
        });
        subscriptions.push(cx.subscribe_in(
            &input,
            window,
            move |this, input, event, window, cx| {
                match event {
                    InputEvent::Confirm => Self::save_width(input, maximum, default, cx),
                    InputEvent::Cancel => {
                        let old = value(&SettingsStore::global(cx).read(cx).settings);
                        input.update(cx, |i, cx| i.set_text(old.to_string(), cx));
                    }
                    InputEvent::Changed => return,
                }
                window.focus(&this.focus, cx);
            },
        ));
        let editor = input.clone();
        subscriptions.push(
            cx.on_blur(&input.focus_handle(cx), window, move |_, _, cx| {
                Self::save_width(&editor, maximum, default, cx);
            }),
        );
        input
    }

    fn save_width(input: &Entity<TextInput>, maximum: bool, default: u16, cx: &mut Context<Self>) {
        let store = SettingsStore::global(cx);
        let s = &store.read(cx).settings;
        let current = if maximum {
            s.tab_max_width
        } else {
            s.tab_width
        };
        let text = input.read(cx).committed_text();
        let trimmed = text.trim();
        let width = if trimmed.is_empty() {
            default
        } else {
            trimmed.parse::<u32>().map_or(current, |width| {
                u16::try_from(width)
                    .unwrap_or(u16::MAX)
                    .clamp(*TAB_WIDTH_RANGE.start(), *TAB_WIDTH_RANGE.end())
            })
        };
        let normalized = width.to_string();
        if text != normalized {
            input.update(cx, |i, cx| i.set_text(normalized, cx));
        }
        if width != current {
            store.update(cx, |store, cx| {
                store.update(
                    |s| {
                        if maximum {
                            s.tab_max_width = width;
                        } else {
                            s.tab_width = width;
                        }
                    },
                    cx,
                )
            });
        }
    }
}

/// Side or top.
pub(super) fn tab_layout_options() -> [(TabLayout, Cow<'static, str>); 2] {
    [
        (TabLayout::Vertical, t!("settings.tabs_side")),
        (TabLayout::Horizontal, t!("settings.tabs_top")),
    ]
}

pub(super) fn tab_layout(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabsSide,
        t!("settings.tabs"),
        None,
        choice(
            "tabs",
            &tab_layout_options(),
            p.s.tab_layout,
            |st, v| st.tab_layout = v,
            p.ui,
        ),
    )
}

pub(super) fn one_tab_per_folder(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabOpen,
        t!("settings.one_tab_per_folder"),
        None,
        switch("one-tab-per-folder", p.s.one_tab_per_folder, |st| {
            st.one_tab_per_folder = !st.one_tab_per_folder;
        }),
    )
}

/// What Ctrl+T does (#90).
pub(super) fn new_tab_options() -> [(NewTabAction, Cow<'static, str>); 3] {
    [
        (NewTabAction::GoToFolder, t!("settings.new_tab_box")),
        (NewTabAction::Home, t!("settings.new_tab_home")),
        (NewTabAction::CurrentFolder, t!("settings.new_tab_here")),
    ]
}

pub(super) fn new_tab(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::TabNew,
        t!("settings.new_tab"),
        None,
        choice(
            "new-tab",
            &new_tab_options(),
            p.s.new_tab,
            |st, v| st.new_tab = v,
            p.ui,
        ),
    )
}

/// What closing the last tab does (#253, #255).
pub(super) fn last_tab_options() -> [(LastTabAction, Cow<'static, str>); 2] {
    [
        (LastTabAction::CloseWindow, t!("settings.last_tab_close")),
        (LastTabAction::Home, t!("settings.last_tab_home")),
    ]
}

pub(super) fn last_tab(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Close,
        t!("settings.last_tab"),
        None,
        choice(
            "last-tab",
            &last_tab_options(),
            p.s.last_tab,
            |st, v| st.last_tab = v,
            p.ui,
        ),
    )
}

/// Also on the right-click menu of the collapsed sidebar; off by default.
pub(super) fn sidebar_peek(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Sidebar,
        t!("settings.sidebar_peek"),
        None,
        switch("sidebar-peek", p.s.sidebar_peek, |st| {
            st.sidebar_peek = !st.sidebar_peek;
        }),
    )
}

pub(super) fn sidebar_follow(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Subfolders,
        t!("settings.sidebar_follow"),
        None,
        switch("sidebar-follow", p.s.sidebar_follow, |st| {
            st.sidebar_follow = !st.sidebar_follow;
        }),
    )
}

/// The Recycle Bin at the end of the favorites; its page's pin button and the sidebar's menus
/// change it too (#308).
pub(super) fn recycle_pinned(p: &Page<'_>, _: &mut Context<SettingsPanel>) -> AnyElement {
    card(
        Icon::Trash,
        t!("settings.recycle_pinned"),
        None,
        switch("recycle-pinned", p.s.recycle_pinned, |st| {
            st.recycle_pinned = !st.recycle_pinned;
        }),
    )
}
