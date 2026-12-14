//! The archive directory in the preview pane and Quick Look. Expanding a folder only changes
//! which rows are drawn; all of its children come from the listing read on the background thread.

use std::collections::HashMap;

use arke_core::archive::{ArchiveDate, ArchiveListing};
use arke_core::filetype::{FileKind, file_kind};
use arke_core::format::format_count;
use arke_core::{Entry, EntryKind};
use gpui::{AnyElement, ClickEvent, Context, Pixels, SharedString, prelude::*};
use rust_i18n::t;

use super::{PreviewBody, PreviewPane};
use crate::a11y::A11yExt as _;
use crate::theme;

struct Node {
    item: usize,
    parent: Option<usize>,
    name: SharedString,
    kind: FileKind,
    children: Vec<usize>,
    bytes: u64,
    expanded: bool,
}

pub(crate) struct ArchiveTree {
    pub(super) listing: ArchiveListing,
    roots: Vec<usize>,
    nodes: Vec<Node>,
}

impl ArchiveTree {
    pub(super) fn new(listing: ArchiveListing) -> Self {
        let listing = listing.into_tree_order();
        let mut folders = HashMap::new();
        let mut nodes = Vec::<Node>::new();
        let mut roots = Vec::new();
        for (item, entry) in listing.items.iter().enumerate() {
            let id = nodes.len();
            if entry.is_dir && folders.contains_key(entry.path.as_str()) {
                continue;
            }
            // Tree order puts both explicit and implied parents before their children.
            let parent = entry
                .path
                .rsplit_once('/')
                .and_then(|(p, _)| folders.get(p))
                .copied();
            if entry.is_dir {
                folders.insert(entry.path.as_str(), id);
            }
            let name = entry.path.rsplit('/').next().unwrap_or(&entry.path);
            let kind = if entry.is_dir {
                FileKind::Folder
            } else {
                file_kind(&Entry::new(name, EntryKind::File, entry.size, None, 0))
            };
            nodes.push(Node {
                item,
                parent,
                name: SharedString::from(name.to_owned()),
                kind,
                children: Vec::new(),
                bytes: entry.size,
                expanded: false,
            });
            match parent {
                Some(parent) => nodes[parent].children.push(id),
                None => roots.push(id),
            }
        }
        for id in (0..nodes.len()).rev() {
            if !nodes[id].children.is_empty() {
                nodes[id].bytes = nodes[id].children.iter().fold(0u64, |total, &child| {
                    total.saturating_add(nodes[child].bytes)
                });
            }
        }
        // Show the archive's top level. A single wrapper may also reveal its small subfolders.
        for &root in &roots {
            nodes[root].expanded = !nodes[root].children.is_empty();
        }
        if let [root] = roots.as_slice() {
            for i in 0..nodes[*root].children.len() {
                let child = nodes[*root].children[i];
                nodes[child].expanded = (1..=24).contains(&nodes[child].children.len());
            }
        }
        Self {
            listing,
            roots,
            nodes,
        }
    }

    fn visible(&self, visit: impl FnMut(usize, &[bool])) {
        super::tree::visible(
            &self.roots,
            |id| {
                let n = &self.nodes[id];
                if n.expanded { &n.children } else { &[] }
            },
            visit,
        );
    }
}

impl PreviewPane {
    pub(super) fn archive_list(
        &self,
        tree: &ArchiveTree,
        look: Option<(f32, Pixels)>,
        scroll: &gpui::UniformListScrollHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let more =
            (tree.listing.files + tree.listing.dirs).saturating_sub(tree.listing.items.len());
        let complete = tree.listing.complete && more == 0;
        let footer = if !complete {
            Some(if tree.listing.complete {
                t!("preview.more_items", count = format_count(more)).into_owned()
            } else {
                t!("preview.more_unknown").into_owned()
            })
        } else if tree.roots.is_empty() {
            Some(t!("list.empty").into_owned())
        } else {
            None
        };
        let prefix = if look.is_some() {
            "look-archive-row"
        } else {
            "archive-row"
        };
        let layout =
            super::tree::TreeLayout::new(prefix, cx.entity_id().as_u64(), look, self.props.width);
        let generation = self.previewer.generation;
        let mut rows = Vec::new();
        tree.visible(|id, guides| rows.push((id, Box::from(guides))));
        layout.list(
            generation,
            rows,
            footer,
            scroll,
            cx,
            move |pane, layout, id, guides, cx| {
                let PreviewBody::Archive(tree) = &pane.preview.as_ref()?.body else {
                    return None;
                };
                let node = &tree.nodes[id];
                let item = &tree.listing.items[node.item];
                let folder = item.is_dir;
                let can_expand = !node.children.is_empty();
                let mut row = layout.row(
                    id,
                    guides,
                    super::tree::TreeItem {
                        parent: node.parent,
                        label: node.name.clone(),
                        kind: node.kind,
                        can_expand,
                        expanded: node.expanded,
                        has_visible_children: node.expanded && can_expand,
                        detail: (folder && complete)
                            .then(|| tn!("info.items", node.children.len()).into_owned()),
                        bytes: (!folder || complete).then_some(node.bytes),
                        date: if layout.show_dates {
                            pane.archive_date(item.modified)
                        } else {
                            SharedString::default()
                        },
                    },
                );
                if can_expand {
                    row = row
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::wash()))
                        .a11y_open_close(node.expanded, cx.entity().downgrade(), move |p, _, cx| {
                            p.toggle_archive_folder(generation, id, cx);
                        })
                        .on_click(cx.listener(move |pane, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            pane.toggle_archive_folder(generation, id, cx);
                        }));
                }
                Some(row.into_any_element())
            },
        )
    }

    fn toggle_archive_folder(&mut self, generation: u64, id: usize, cx: &mut Context<Self>) {
        if self.previewer.generation == generation
            && let Some(PreviewBody::Archive(tree)) = self.preview.as_mut().map(|p| &mut p.body)
            && let Some(node) = tree.nodes.get_mut(id)
        {
            node.expanded = !node.expanded;
            cx.notify();
        }
    }

    fn archive_date(&self, date: Option<ArchiveDate>) -> SharedString {
        match date {
            Some(ArchiveDate::Local(d)) => format!(
                "{:04}-{:02}-{:02} {:02}:{:02}",
                d.year(),
                d.month(),
                d.day(),
                d.hour(),
                d.minute()
            )
            .into(),
            Some(ArchiveDate::Instant(time)) => self.date_text(Some(time), true),
            None => SharedString::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arke_core::archive::ArchiveItem;

    #[test]
    fn guides_end_at_the_last_sibling_and_folder_sizes_include_descendants() {
        let files = ["app/bin/x", "app/doc/x", "app/readme", "top"];
        let mut tree = ArchiveTree::new(ArchiveListing {
            items: files
                .into_iter()
                .map(|path| ArchiveItem {
                    path: path.to_owned(),
                    size: 2,
                    is_dir: false,
                    modified: None,
                })
                .collect(),
            files: files.len(),
            size: 8,
            complete: true,
            ..Default::default()
        });
        for node in &mut tree.nodes {
            node.expanded = true;
        }
        let mut rows = Vec::new();
        tree.visible(|id, guides| {
            let node = &tree.nodes[id];
            rows.push((
                tree.listing.items[node.item].path.as_str(),
                guides.to_vec(),
                node.bytes,
            ));
        });
        assert_eq!(
            rows,
            [
                ("app", vec![], 6),
                ("app/bin", vec![true], 2),
                ("app/bin/x", vec![true, false], 2),
                ("app/doc", vec![true], 2),
                ("app/doc/x", vec![true, false], 2),
                ("app/readme", vec![false], 2),
                ("top", vec![], 2),
            ]
        );
    }
}
