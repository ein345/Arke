//! Ordinary folders use the same preview rows as archives. A folder row gets a count first;
//! opening it loads the rows themselves. Closing it retains their listing and expansion state.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use arke_core::filetype::file_kind;
use arke_core::format::format_count;
use arke_core::{Entry, EntryKind, Fs, SortSpec};
use gpui::{AnyElement, ClickEvent, Context, Pixels, SharedString, prelude::*};
use rust_i18n::t;

use super::super::{AppEvent, sizes, spawn_thread};
use super::tree::{self, TreeItem, TreeLayout};
use super::{FOLDER_ITEMS, PreviewBody, PreviewEvent, PreviewPane};
use crate::a11y::A11yExt as _;
use crate::theme;

pub(crate) struct FolderListing {
    entries: Vec<Entry>,
    total: usize,
}

impl FolderListing {
    pub(super) fn read(
        fs: &dyn Fs,
        path: &Path,
        show_hidden: bool,
        sort: SortSpec,
    ) -> std::io::Result<Self> {
        let mut entries: Vec<_> = fs
            .read_dir(path)?
            .filter_map(Result::ok)
            .filter(|entry| !entry.concealed(show_hidden))
            .collect();
        sort.sort(&mut entries);
        let total = entries.len();
        entries.truncate(FOLDER_ITEMS);
        Ok(Self { entries, total })
    }
}

enum Children {
    Unread,
    Loading,
    Ready { ids: Vec<usize>, total: usize },
    Failed(String),
}

struct Node {
    entry: Entry,
    path: PathBuf,
    parent: Option<usize>,
    expanded: bool,
    children: Children,
    count: Option<usize>,
}

impl Node {
    fn expandable(&self) -> bool {
        self.entry.is_dir_like() && !self.entry.is_cloud_placeholder()
    }

    fn detail(&self) -> Option<String> {
        match &self.children {
            Children::Ready { ids, total } => {
                let count = tn!("info.items", *total).into_owned();
                if self.expanded && *total > ids.len() {
                    Some(format!("{count} · {}", more_items(total - ids.len())))
                } else {
                    Some(count)
                }
            }
            Children::Loading if self.expanded => Some(t!("info.loading").into_owned()),
            Children::Failed(error) if self.expanded => Some(error.clone()),
            _ => self
                .count
                .map(|count| tn!("info.items", count).into_owned()),
        }
    }
}

fn more_items(count: usize) -> String {
    t!("preview.more_items", count = format_count(count)).into_owned()
}

pub(crate) struct FolderTree {
    pub(crate) total: usize,
    roots: Vec<usize>,
    nodes: Vec<Node>,
    /// Background counts stop as soon as the preview changes.
    alive: Arc<()>,
}

impl FolderTree {
    pub(super) fn new(path: &Path, listing: FolderListing) -> Self {
        let mut tree = Self {
            total: listing.total,
            roots: Vec::new(),
            nodes: Vec::new(),
            alive: Arc::new(()),
        };
        tree.roots = tree.append(None, path, listing.entries);
        tree
    }

    fn append(&mut self, parent: Option<usize>, path: &Path, entries: Vec<Entry>) -> Vec<usize> {
        let start = self.nodes.len();
        self.nodes.extend(entries.into_iter().map(|entry| Node {
            path: path.join(&*entry.name),
            entry,
            parent,
            expanded: false,
            children: Children::Unread,
            count: None,
        }));
        (start..self.nodes.len()).collect()
    }

    fn visible_children(&self, id: usize) -> &[usize] {
        let node = &self.nodes[id];
        match &node.children {
            Children::Ready { ids, .. } if node.expanded => ids,
            _ => &[],
        }
    }
}

impl PreviewPane {
    /// Count just the immediate children of newly listed local folders. This gives collapsed
    /// folders a count without retaining their contents or following junctions or cloud entries.
    pub(super) fn count_folder_rows(&self, start: usize) {
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        let PreviewBody::Folder(tree) = &preview.body else {
            return;
        };
        if arke_core::remote::is_remote(&preview.path)
            || arke_core::fs::is_network_path(&preview.path)
        {
            return;
        }
        let folders: Vec<_> = tree
            .nodes
            .iter()
            .enumerate()
            .skip(start)
            .filter(|(_, n)| n.entry.kind == EntryKind::Dir && !n.entry.is_cloud_placeholder())
            .map(|(id, n)| (id, n.path.clone()))
            .collect();
        if folders.is_empty() {
            return;
        }
        let alive = Arc::downgrade(&tree.alive);
        let generation = self.previewer.generation;
        let show_hidden = self.props.show_hidden;
        let fs = Arc::clone(&self.services.fs);
        let tx = self.events_tx.clone();
        spawn_thread("preview-folder-counts", move || {
            #[cfg(not(test))]
            crate::platform::sys::lower_io_priority();
            let mut counts = Vec::new();
            let mut sent = std::time::Instant::now();
            for (id, path) in folders {
                if alive.strong_count() == 0 {
                    return;
                }
                if let Ok(entries) = fs.read_dir(&path) {
                    let mut count = 0;
                    for entry in entries {
                        if alive.strong_count() == 0 {
                            return;
                        }
                        if entry.is_ok_and(|e| !e.concealed(show_hidden)) {
                            count += 1;
                        }
                    }
                    counts.push((id, count));
                }
                if !counts.is_empty() && sent.elapsed() >= std::time::Duration::from_millis(80) {
                    let _ = tx.send(AppEvent::PreviewFolderCounts {
                        generation,
                        counts: std::mem::take(&mut counts),
                    });
                    sent = std::time::Instant::now();
                }
            }
            if !counts.is_empty() && alive.strong_count() > 0 {
                let _ = tx.send(AppEvent::PreviewFolderCounts { generation, counts });
            }
        });
    }

    pub(super) fn handle_folder_counts(
        &mut self,
        generation: u64,
        counts: Vec<(usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        if self.previewer.generation == generation
            && let Some(PreviewBody::Folder(tree)) = self.preview.as_mut().map(|p| &mut p.body)
        {
            for (id, count) in counts {
                tree.nodes[id].count = Some(count);
            }
            cx.notify();
        }
    }

    pub(super) fn folder_list(
        &self,
        tree: &FolderTree,
        look: Option<(f32, Pixels)>,
        scroll: &gpui::UniformListScrollHandle,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefix = if look.is_some() {
            "look-folder-row"
        } else {
            "folder-row"
        };
        let layout = TreeLayout::new(prefix, cx.entity_id().as_u64(), look, self.props.width);
        let generation = self.previewer.generation;
        let sizes = sizes::shared(cx);
        let mut rows = Vec::new();
        tree::visible(
            &tree.roots,
            |id| tree.visible_children(id),
            |id, guides| rows.push((id, Box::from(guides))),
        );
        let more = tree.total - tree.roots.len();
        let footer = if more > 0 {
            Some(more_items(more))
        } else if tree.total == 0 {
            Some(t!("list.empty").into_owned())
        } else {
            None
        };
        layout.list(
            generation,
            rows,
            footer,
            scroll,
            cx,
            move |pane, layout, id, guides, cx| {
                let PreviewBody::Folder(tree) = &pane.preview.as_ref()?.body else {
                    return None;
                };
                let node = &tree.nodes[id];
                let entry = &node.entry;
                let item = TreeItem {
                    parent: node.parent,
                    label: SharedString::from(Arc::clone(
                        entry.shown.as_ref().unwrap_or(&entry.name),
                    )),
                    kind: file_kind(entry),
                    can_expand: node.expandable(),
                    expanded: node.expanded,
                    has_visible_children: !tree.visible_children(id).is_empty(),
                    detail: node.detail(),
                    bytes: if entry.is_dir_like() {
                        sizes.reusable(&node.path, entry.modified)
                    } else {
                        Some(entry.size)
                    },
                    date: if layout.show_dates {
                        pane.date_text(entry.modified, true)
                    } else {
                        SharedString::default()
                    },
                };
                let row = layout
                    .row(id, guides, item)
                    .when(entry.is_hidden(), |d| d.text_color(theme::text_subtle()))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::wash()))
                    .when(node.expandable(), |d| {
                        d.a11y_open_close(
                            node.expanded,
                            cx.entity().downgrade(),
                            move |pane, _, cx| {
                                pane.activate_folder_row(generation, id, cx);
                            },
                        )
                    })
                    .on_click(cx.listener(move |pane, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        pane.activate_folder_row(generation, id, cx);
                    }));
                Some(row.into_any_element())
            },
        )
    }

    fn activate_folder_row(&mut self, generation: u64, id: usize, cx: &mut Context<Self>) {
        if generation != self.previewer.generation {
            return;
        }
        let Some(PreviewBody::Folder(tree)) = self.preview.as_mut().map(|p| &mut p.body) else {
            return;
        };
        let node = &mut tree.nodes[id];
        if !node.expandable() {
            if let Some(dir) = node.path.parent() {
                cx.emit(PreviewEvent::EnterSelecting {
                    dir: dir.to_owned(),
                    name: Arc::clone(&node.entry.name),
                });
            }
            return;
        }
        node.expanded = !node.expanded;
        if node.expanded && matches!(node.children, Children::Unread | Children::Failed(_)) {
            node.children = Children::Loading;
            let path = node.path.clone();
            let fs = Arc::clone(&self.services.fs);
            let tx = self.events_tx.clone();
            let (show_hidden, sort) = (self.props.show_hidden, self.props.sort);
            spawn_thread("preview-folder", move || {
                let listing = FolderListing::read(fs.as_ref(), &path, show_hidden, sort);
                let _ = tx.send(AppEvent::PreviewFolderChildren {
                    generation,
                    id,
                    listing,
                });
            });
        }
        cx.notify();
    }

    pub(super) fn handle_folder_children(
        &mut self,
        generation: u64,
        id: usize,
        listing: std::io::Result<FolderListing>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.previewer.generation {
            return;
        }
        let Some(PreviewBody::Folder(tree)) = self.preview.as_mut().map(|p| &mut p.body) else {
            return;
        };
        if !matches!(
            tree.nodes.get(id).map(|n| &n.children),
            Some(Children::Loading)
        ) {
            return;
        }
        let start = tree.nodes.len();
        tree.nodes[id].children = match listing {
            Ok(listing) => {
                let path = tree.nodes[id].path.clone();
                let ids = tree.append(Some(id), &path, listing.entries);
                Children::Ready {
                    ids,
                    total: listing.total,
                }
            }
            Err(e) => Children::Failed(e.to_string()),
        };
        self.count_folder_rows(start);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arke_core::{EntryKind, SortColumn, fake::FakeFs};

    #[test]
    fn folder_listing_filters_and_sorts_before_limiting_rows() {
        let path = Path::new("preview-children");
        let fs = FakeFs::new();
        let mut entries: Vec<_> = (1..=FOLDER_ITEMS)
            .map(|size| Entry::new(format!("{size}.txt"), EntryKind::File, size as u64, None, 0))
            .collect();
        entries.push(Entry::new("hidden.txt", EntryKind::File, 900, None, 0x2));
        fs.insert_dir(path, entries);
        let sort = SortSpec::by(SortColumn::Size, false, true);
        let visible = FolderListing::read(fs.as_ref(), path, false, sort).unwrap();
        assert_eq!(visible.total, FOLDER_ITEMS);
        assert_eq!(visible.entries[0].size, FOLDER_ITEMS as u64);
        let all = FolderListing::read(fs.as_ref(), path, true, sort).unwrap();
        assert_eq!(all.total, FOLDER_ITEMS + 1);
        assert_eq!(all.entries.len(), FOLDER_ITEMS);
        assert_eq!(&*all.entries[0].name, "hidden.txt");
    }
}
