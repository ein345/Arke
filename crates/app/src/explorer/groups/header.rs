//! A grouping chosen in this folder's header. Order the top-level entries once so the
//! list, selection, tree and section headers all use the same indices.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::Arc;

use arke_core::{DateSection, Entry};
use gpui::{Context, SharedString};
use rust_i18n::t;

use super::{
    Explorer, ListOf, Today, ViewMode, attributes_group, date_label, day_buckets, extension_group,
    name_group, size_bucket, size_label,
};
use crate::explorer::sizes::FolderSize;
use crate::prefs::Col;

#[derive(Default, PartialEq, Eq)]
enum Choice {
    #[default]
    FollowSettings,
    Column(Col),
    Off,
}

#[derive(Default)]
pub(super) struct HeaderGrouping {
    choice: Choice,
    revision: u64,
    today: Option<Today>,
    locale: String,
    pub(super) ordered: RefCell<Option<Ordered>>,
}

pub(super) struct Ordered {
    source: ListOf,
    entries: Arc<Vec<Entry>>,
    pub(super) sections: Vec<(SharedString, usize)>,
}

#[derive(PartialOrd, Ord, PartialEq, Eq)]
enum Bucket {
    Text(String),
    Date(Reverse<DateSection>),
    Size(Reverse<usize>),
    Unknown,
}

impl Bucket {
    fn label(self) -> SharedString {
        match self {
            Self::Text(text) => text.into(),
            Self::Date(Reverse(section)) => date_label(section).into(),
            Self::Size(Reverse(bucket)) => size_label(bucket).into(),
            Self::Unknown => t!("group.unknown").into(),
        }
    }
}

impl Explorer {
    pub(in crate::explorer) fn explicit_group_column(&self) -> Option<Col> {
        match self.sections.header.choice {
            Choice::Column(col) if self.view_mode == ViewMode::Details && !self.search.mode => {
                Some(col)
            }
            _ => None,
        }
    }

    pub(in crate::explorer) fn header_group_column(&self) -> Option<Col> {
        match self.sections.header.choice {
            Choice::FollowSettings if self.display.group_rows => Col::ALL
                .into_iter()
                .find(|col| col.sort_column() == Some(self.sort.column)),
            _ => self.explicit_group_column(),
        }
    }

    pub(in crate::explorer) fn reset_header_grouping(&mut self) {
        self.sections.header = HeaderGrouping::default();
        self.sections.cache.clear();
        self.reset_collapsed_groups();
    }

    pub(in crate::explorer) fn set_header_grouping(
        &mut self,
        col: Option<Col>,
        cx: &mut Context<Self>,
    ) {
        self.reset_header_grouping();
        self.sections.header.choice = col.map_or(Choice::Off, Choice::Column);
        self.sync_header_groups();
        self.ensure_sorted(cx);
        self.resolve_cursor();
        cx.notify();
    }

    pub(in crate::explorer) fn follows_group_setting(&self) -> bool {
        self.sections.header.choice == Choice::FollowSettings
    }

    /// Refresh sections when a displayed value arrives or a relative date bucket changes.
    pub(in crate::explorer) fn sync_header_groups(&mut self) {
        let Some(col) = self.explicit_group_column() else {
            return;
        };
        let today = matches!(col, Col::Created | Col::Modified)
            .then(|| day_buckets(self.services.shell.as_ref()));
        let revision = match col {
            Col::Size => self.folder_sizes.revision().unwrap_or_default(),
            Col::Type => u64::from(arke_core::format::type_names_version()),
            Col::Dimensions => self.dimensions.revision,
            Col::LinkTarget => self.details.link_revision(),
            _ => 0,
        };
        let header = &mut self.sections.header;
        let locale = rust_i18n::locale();
        if (header.today, header.revision) != (today, revision) || header.locale != *locale {
            header.today = today;
            header.revision = revision;
            if header.locale != *locale {
                header.locale = locale.to_string();
                self.sections.collapsed.clear();
            }
            header.ordered.get_mut().take();
            self.resolve_cursor();
        }
    }

    fn header_bucket(&self, col: Col, entry: &Entry) -> Bucket {
        match col {
            Col::Name => Bucket::Text(name_group(entry.shown_name().chars().next())),
            Col::Type => Bucket::Text(arke_core::format::type_label(entry)),
            Col::Created | Col::Modified => {
                let time = if col == Col::Created {
                    entry.created
                } else {
                    entry.modified
                };
                Bucket::Date(Reverse(
                    self.sections
                        .header
                        .today
                        .expect("date grouping initialized")
                        .section(time),
                ))
            }
            Col::Size => {
                let bytes = if entry.is_dir_like() {
                    let FolderSize::Known { bytes, .. } = self.folder_size(&entry.name) else {
                        return Bucket::Unknown;
                    };
                    bytes
                } else {
                    entry.size
                };
                Bucket::Size(Reverse(size_bucket(bytes)))
            }
            Col::Extension => Bucket::Text(extension_group(entry)),
            Col::Attributes => Bucket::Text(attributes_group(entry)),
            Col::LinkTarget => self
                .link_target_text(entry)
                .map_or(Bucket::Unknown, |v| Bucket::Text(v.to_string())),
            Col::Dimensions => {
                let text = self.dimensions_text(entry);
                if text.is_empty() {
                    Bucket::Unknown
                } else {
                    Bucket::Text(text.to_string())
                }
            }
            Col::Location => unreachable!("Location belongs to search results"),
        }
    }

    /// Partition an already sorted listing, preserving its order within each section.
    pub(in crate::explorer) fn header_grouped_entries(
        &self,
        source: &Arc<Vec<Entry>>,
    ) -> Arc<Vec<Entry>> {
        let Some(col) = self.explicit_group_column() else {
            return Arc::clone(source);
        };
        let mut cache = self.sections.header.ordered.borrow_mut();
        if let Some(ordered) = cache.as_ref().filter(|v| v.source.is(source)) {
            return Arc::clone(&ordered.entries);
        }
        let mut buckets = BTreeMap::new();
        for entry in source.iter() {
            buckets
                .entry(self.header_bucket(col, entry))
                .or_insert_with(Vec::new)
                .push(entry.clone());
        }
        let mut entries = Vec::with_capacity(source.len());
        let mut sections = Vec::with_capacity(buckets.len());
        for (bucket, mut items) in buckets {
            sections.push((bucket.label(), items.len()));
            entries.append(&mut items);
        }
        let entries = Arc::new(entries);
        *cache = Some(Ordered {
            source: ListOf::new(source),
            entries: Arc::clone(&entries),
            sections,
        });
        entries
    }
}
