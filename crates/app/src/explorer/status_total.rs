//! The current folder's size in the status row (#775).
//!
//! The status row shows sizes as soon as a listing finishes. The direct files come from the
//! listing. The background walk applies the listing's hidden-item rules at every depth.
//!
//! - The files directly in the folder come first, from the listing ("12 KB in files").
//! - With subfolders, "Calculating…" follows, then the total with everything below ("3.4 GB with
//!   subfolders"). A folder with none has no second number.
//! - Leaving the folder, or searching, hides it again, and stops the walk.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use arke_core::format::format_size;
use arke_core::{Entry, EntryKind};
use gpui::{Context, Task};
use rust_i18n::t;

use super::sizes::{Total, TotalWalk};
use super::{AppEvent, Explorer};

/// The size displayed for the current listing.
#[derive(Default)]
pub(super) struct StatusTotal {
    shown: Option<Shown>,
    /// A late result from a previous listing must not update the current row.
    requests: u64,
}

impl StatusTotal {
    /// Drop the previous walk on content changes. Sorting the same entries needs no new walk.
    pub(super) fn invalidate(&mut self) {
        self.shown = None;
    }
}

/// What the row says of the folder.
struct Shown {
    request: u64,
    /// Size of the files directly in the folder, from its listing.
    files: u64,
    /// The folder has subfolders, so there is more than `files` to wait for.
    has_folders: bool,
    total: Total,
    /// Dropping the task cancels a scheduled walk or drops the walk it owns.
    walk: Option<Task<TotalWalk>>,
}

impl Explorer {
    /// Whether the status row is showing a completed directory listing.
    pub(super) fn status_total_available(&self) -> bool {
        !self.search.mode
            && !self.show_loading
            && self.failed.is_none()
            && self.model.as_ref().is_some_and(|m| m.complete)
    }

    /// Start once per completed listing. Dropping a previous walk stops work for the old folder.
    pub(super) fn sync_status_total(&mut self, cx: &mut Context<Self>) {
        if !self.display.status_chip || !self.status_total_available() {
            self.status_total.shown = None;
            return;
        }
        let Some(model) = self.model.as_ref() else {
            return;
        };
        if self.status_total.shown.is_some() {
            return;
        }
        let files: u64 = model
            .entries
            .iter()
            .filter(|e| e.kind == EntryKind::File)
            .map(|e| e.size)
            .sum();
        let has_folders = model.entries.iter().any(|e| e.kind == EntryKind::Dir);
        self.status_total.requests += 1;
        let request = self.status_total.requests;
        let (total, walk) = if has_folders {
            let dir = model.path.clone();
            let entries = Arc::clone(&model.entries);
            let services = self.services.clone();
            let show_hidden = self.display.show_hidden;
            let tx = self.events_tx.clone();
            // A pane the user is passing through shouldn't start scanning an entire drive.
            let walk = cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                cx.update(|cx| {
                    TotalWalk::for_status(
                        cx,
                        move |cancel| {
                            if arke_core::remote::is_remote(&dir)
                                || !services.shell.is_local_disk(&dir)
                            {
                                return None;
                            }
                            visible_total(&*services.fs, &dir, &entries, files, show_hidden, cancel)
                        },
                        move |bytes| {
                            let _ = tx.send(AppEvent::StatusFolderTotal { request, bytes });
                        },
                    )
                })
            });
            (Total::Calculating, Some(walk))
        } else {
            (Total::Known(files), None)
        };
        self.status_total.shown = Some(Shown {
            request,
            files,
            has_folders,
            total,
            walk,
        });
    }

    /// The walk finished (`None`: the folder couldn't be read).
    pub(super) fn handle_status_total(
        &mut self,
        request: u64,
        bytes: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(shown) = self
            .status_total
            .shown
            .as_mut()
            .filter(|s| s.request == request)
        {
            shown.total = Total::found(bytes);
            shown.walk = None;
            cx.notify();
        }
    }

    /// What the row adds after the item count while the size is shown.
    pub(super) fn status_total_parts(&self) -> Vec<String> {
        let Some(shown) = self.status_total.shown.as_ref() else {
            return Vec::new();
        };
        let mut parts = vec![t!("info.size_files", size = format_size(shown.files)).into_owned()];
        if shown.has_folders {
            match shown.total {
                Total::Calculating => parts.push(t!("props.calculating").into_owned()),
                Total::Known(bytes) => {
                    parts.push(t!("info.size_total", size = format_size(bytes)).into_owned());
                }
                Total::Unknown => {}
            }
        }
        parts
    }
}

/// The root listing is already filtered. Only descend into visible directories, skipping links
/// just like the regular folder-size walk. An unreadable subfolder contributes no bytes.
fn visible_total(
    fs: &dyn arke_core::fs::Fs,
    root: &std::path::Path,
    entries: &[Entry],
    mut bytes: u64,
    show_hidden: bool,
    cancel: &AtomicBool,
) -> Option<u64> {
    let mut dirs: Vec<_> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::Dir)
        .map(|e| root.join(&*e.name))
        .collect();
    while let Some(dir) = dirs.pop() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(children) = fs.read_dir(&dir) else {
            continue;
        };
        for child in children.flatten() {
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            if child.concealed(show_hidden) {
                continue;
            }
            match child.kind {
                EntryKind::File => bytes += child.size,
                EntryKind::Dir => dirs.push(dir.join(&*child.name)),
                EntryKind::Link { .. } => {}
            }
        }
    }
    Some(bytes)
}
