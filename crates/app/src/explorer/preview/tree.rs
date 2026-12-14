//! Shared layout, branch lines and traversal for archive and filesystem preview trees.
use super::PreviewPane;
use crate::a11y::A11yExt as _;
use crate::assets::Icon;
use crate::explorer::kind_icon;
use crate::theme;
use arke_core::filetype::FileKind;
use arke_core::format::format_size;
use gpui::{AnyElement, Div, FontWeight, Pixels, SharedString, Stateful, div, prelude::*, px, svg};

pub(super) struct TreeLayout {
    scale: f32,
    pub(super) show_dates: bool,
    entity: u64,
    prefix: &'static str,
}

pub(super) struct TreeItem {
    pub parent: Option<usize>,
    pub label: SharedString,
    pub kind: FileKind,
    pub can_expand: bool,
    pub expanded: bool,
    pub has_visible_children: bool,
    pub detail: Option<String>,
    pub bytes: Option<u64>,
    pub date: SharedString,
}

impl TreeLayout {
    pub(super) fn new(
        prefix: &'static str,
        entity: u64,
        look: Option<(f32, Pixels)>,
        pane_width: Pixels,
    ) -> Self {
        let (scale, width) = look.unwrap_or((1., pane_width));
        Self {
            prefix,
            entity,
            scale,
            show_dates: width > theme::scaled_px(if look.is_some() { 420. } else { 330. }) * scale,
        }
    }
    pub(super) fn row(&self, id: usize, guides: &[bool], item: TreeItem) -> Stateful<Div> {
        let scale = self.scale;
        let prefix = self.prefix;
        let step = theme::s_16() * scale;
        let height = (theme::s_24() + theme::s_4()) * scale;
        let metadata = || {
            div()
                .flex_none()
                .text_size(theme::fs_12() * scale)
                .text_color(theme::text_subtle())
        };
        div()
            .id((prefix, id))
            .debug_selector(move || format!("{prefix}-{id}"))
            .h(height)
            .text_size(theme::fs_14() * scale)
            .w_full()
            .px(theme::s_4())
            .rounded(theme::r_4())
            .flex()
            .flex_none()
            .items_center()
            .overflow_hidden()
            .a11y(gpui::Role::TreeItem, item.label.clone())
            .aria_level(guides.len() + 1)
            .when(crate::a11y::active(), |d| {
                let key = |i| SharedString::from(format!("{prefix}-{}-{i}", self.entity));
                d.a11y_tree_row(
                    item.expanded.then(|| key(id)).as_ref(),
                    item.parent.map(key).as_ref(),
                )
            })
            .children(branches(guides, step, height))
            .child(disclosure(
                item.can_expand,
                item.expanded,
                item.has_visible_children,
                step,
                height,
                scale,
            ))
            .child(if item.kind == FileKind::Folder {
                kind_icon(FileKind::Folder, theme::icon() * scale)
            } else {
                file_badge(&item.label, item.kind, scale)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme::s_6())
                    .px(theme::s_6())
                    .flex_1()
                    .min_w_0()
                    .child(div().min_w_0().truncate().child(item.label))
                    .when_some(item.detail, |d, detail| d.child(metadata().child(detail))),
            )
            .child(
                metadata()
                    .w(theme::scaled_px(70.) * scale)
                    .text_right()
                    .when_some(item.bytes, |d, bytes| d.child(format_size(bytes))),
            )
            .when(self.show_dates, |d| {
                d.child(
                    metadata()
                        .w(theme::scaled_px(130.) * scale)
                        .text_right()
                        .child(item.date),
                )
            })
    }
}

fn extension_label(name: &str) -> String {
    name.rsplit_once('.')
        .filter(|(stem, ext)| !stem.is_empty() && !ext.is_empty() && ext.chars().count() <= 5)
        .map_or_else(
            || "·".to_owned(),
            |(_, ext)| {
                ext.chars()
                    .take(4)
                    .flat_map(char::to_uppercase)
                    .take(4)
                    .collect()
            },
        )
}

fn file_badge(name: &str, kind: FileKind, scale: f32) -> AnyElement {
    let color = match kind {
        FileKind::Executable => theme::synced(),
        FileKind::Text | FileKind::Other | FileKind::Shortcut => theme::text_subtle(),
        _ => theme::file_glyph(kind).map_or_else(theme::text_subtle, |(_, color)| {
            theme::blend(
                color,
                theme::text(),
                if theme::is_dark() { 0.45 } else { 0.20 },
            )
        }),
    };
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(theme::scaled_px(32.) * scale)
        .h(theme::s_16() * scale)
        .rounded(theme::r_4())
        .bg(color.opacity(0.16))
        .text_color(color)
        .text_size(theme::fs_11() * scale)
        .font_weight(FontWeight::BOLD)
        .child(extension_label(name))
        .into_any_element()
}

impl TreeLayout {
    /// The scrollbar and the virtual list share the pane's scroll offset. Building the row widgets
    /// and formatting their metadata only for the visible range keeps large expanded trees cheap.
    pub(super) fn list(
        self,
        generation: u64,
        rows: Vec<(usize, Box<[bool]>)>,
        footer: Option<String>,
        scroll: &gpui::UniformListScrollHandle,
        cx: &mut gpui::Context<PreviewPane>,
        row: impl Fn(
            &PreviewPane,
            &Self,
            usize,
            &[bool],
            &mut gpui::Context<PreviewPane>,
        ) -> Option<AnyElement>
        + 'static,
    ) -> AnyElement {
        let count = rows.len() + usize::from(footer.is_some());
        let height = (theme::s_24() + theme::s_4()) * self.scale;
        let list = gpui::uniform_list(
            self.prefix,
            count,
            cx.processor(move |pane, range: std::ops::Range<usize>, _, cx| {
                if pane.previewer.generation != generation {
                    return Vec::new();
                }
                range
                    .filter_map(|i| match rows.get(i) {
                        Some((id, guides)) => row(pane, &self, *id, guides, cx),
                        None => footer.as_ref().map(|text| {
                            div()
                                .h(height)
                                .px(theme::s_8())
                                .flex()
                                .items_center()
                                .text_size(theme::fs_12() * self.scale)
                                .text_color(theme::text_subtle())
                                .child(text.clone())
                                .into_any_element()
                        }),
                    })
                    .collect()
            }),
        )
        .size_full()
        .track_scroll(scroll);
        div()
            .size_full()
            .id("preview-tree")
            .role(gpui::Role::Tree)
            .child(list)
            .into_any_element()
    }
}

/// Visit visible rows in order. A guide is true if another sibling follows at that level.
pub(super) fn visible<'a>(
    roots: &[usize],
    children_of: impl Fn(usize) -> &'a [usize],
    mut visit: impl FnMut(usize, &[bool]),
) {
    let mut stack = Vec::new();
    let mut guides = Vec::new();
    let children = |stack: &mut Vec<_>, ids: &[usize], depth| {
        stack.extend(
            ids.iter()
                .enumerate()
                .rev()
                .map(|(i, &id)| (id, depth, i + 1 < ids.len())),
        );
    };
    children(&mut stack, roots, 0usize);
    while let Some((id, depth, has_next)) = stack.pop() {
        guides.truncate(depth.saturating_sub(1));
        if depth > 0 {
            guides.push(has_next);
        }
        visit(id, &guides);
        children(&mut stack, children_of(id), depth + 1);
    }
}

/// The last column joins the row to its parent. Earlier columns continue wherever an ancestor
/// still has a sibling below it. Cap the drawn indent so a deep name stays reachable.
fn branches(guides: &[bool], step: Pixels, height: Pixels) -> impl Iterator<Item = gpui::Div> + '_ {
    let start = guides.len().saturating_sub(8);
    guides[start..]
        .iter()
        .enumerate()
        .map(move |(i, &continues)| {
            let elbow = start + i + 1 == guides.len();
            let line = || div().absolute().bg(theme::line()).left(step / 2.);
            div()
                .relative()
                .w(step)
                .h(height)
                .flex_none()
                .when(continues || elbow, |d| {
                    d.child(line().top_0().w(px(1.)).h(if continues {
                        height
                    } else {
                        height / 2.
                    }))
                })
                .when(elbow, |d| {
                    d.child(line().top(height / 2.).right_0().h(px(1.)))
                })
        })
}

/// The connector below an expanded chevron meets the first child's branch on the next row.
fn disclosure(
    can_expand: bool,
    expanded: bool,
    has_visible_children: bool,
    step: Pixels,
    height: Pixels,
    scale: f32,
) -> gpui::Div {
    let icon = theme::icon_sm() * scale;
    div()
        .relative()
        .w(step)
        .h(height)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when(has_visible_children, |d| {
            d.child(
                div()
                    .absolute()
                    .left(step / 2.)
                    .bottom_0()
                    .w(px(1.))
                    .h((height - icon) / 2.)
                    .bg(theme::line()),
            )
        })
        .when(can_expand, |d| {
            d.child(
                svg()
                    .path(Icon::ChevronRight.path())
                    .size(icon)
                    .text_color(theme::text_subtle())
                    .when(expanded, |s| {
                        s.with_transformation(gpui::Transformation::rotate(gpui::percentage(0.25)))
                    }),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::extension_label;

    #[test]
    fn file_badges_use_the_last_extension_and_fit_the_tile() {
        for (name, badge) in [
            ("说明.TxT", "TXT"),
            ("app.exe", "EXE"),
            ("setup.tar.gz", "GZ"),
            ("book.xlsx", "XLSX"),
            ("index.xhtml", "XHTM"),
            (".gitignore", "·"),
            ("README", "·"),
            ("a.", "·"),
            ("a.longextension", "·"),
        ] {
            assert_eq!(extension_label(name), badge);
        }
    }
}
