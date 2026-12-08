//! The Type menu lists the groups and extensions of the unfiltered folder listing.

use std::collections::BTreeMap;

use arke_core::filetype::kind_for_extension;
use arke_core::format::format_count;
use arke_core::index_query::{self as iq, TypeFilter};
use arke_core::{DirModel, Entry, Gen};
use rust_i18n::t;

use super::filters::{MenuChoice, type_label};

#[derive(Default)]
pub(super) struct FolderTypes {
    revision: Option<(Gen, u64)>,
    groups: [usize; TypeFilter::ALL.len()],
    extensions: Vec<(String, usize)>,
}

impl FolderTypes {
    fn count(&mut self, entries: &[Entry]) {
        self.groups.fill(0);
        let mut counts = BTreeMap::new();
        for entry in entries {
            if entry.is_dir_like() {
                self.groups[0] += 1;
            } else {
                *counts.entry(entry.extension()).or_default() += 1;
            }
        }
        self.extensions.clear();
        for (ext, count) in counts {
            let kind = kind_for_extension(ext);
            for (group, total) in TypeFilter::ALL.iter().zip(&mut self.groups) {
                if group.has(kind) {
                    *total += count;
                }
            }
            self.extensions.push((ext.to_owned(), count));
        }
    }

    pub(super) fn choices(&mut self, model: Option<&DirModel>, query: &str) -> Vec<MenuChoice> {
        let revision = model.map(|m| (m.generation, m.version));
        if self.revision != revision {
            self.count(model.map_or(&[], |m| m.entries.as_slice()));
            self.revision = revision;
        }
        let selected = iq::type_menu_terms(query);
        let mut rows = vec![MenuChoice {
            label: t!("filter.any_type").into_owned(),
            term: None,
            selected: selected.is_empty(),
        }];
        let mut add = |label: String, term: String, count: usize| {
            if count == 0 {
                return;
            }
            rows.push(MenuChoice {
                label: format!("{label} ({})", format_count(count)),
                selected: selected.contains(&term),
                term: Some(term),
            });
        };
        for (group, count) in TypeFilter::ALL.into_iter().zip(self.groups) {
            add(
                type_label(group).into_owned(),
                format!("type:{}", group.keyword()),
                count,
            );
        }
        for (ext, count) in &self.extensions {
            add(extension_label(ext), iq::extension_type_term(ext), *count);
        }
        // Independent typed constraints such as `file:` or `ext:jpg;png` can also be unchecked.
        for term in selected.iter().filter(|term| !term.starts_with("type:")) {
            let parsed = iq::Query::parse(term, iq::Clock::default());
            let count = match parsed.kind {
                Some(iq::Kind::Folder) => self.groups[0],
                Some(iq::Kind::File) => self.extensions.iter().map(|(_, n)| n).sum(),
                None => self
                    .extensions
                    .iter()
                    .filter(|(ext, _)| parsed.ext.contains(ext))
                    .map(|(_, n)| n)
                    .sum(),
            };
            add(term.clone(), term.clone(), count);
        }
        rows
    }

    /// Number of rows between "Any type" and the extension choices.
    pub(super) fn visible_groups(&self) -> usize {
        self.groups.iter().filter(|&&count| count > 0).count()
    }
}

fn extension_label(ext: &str) -> String {
    if ext.is_empty() {
        t!("group.no_extension").into_owned()
    } else {
        format!(".{ext}")
    }
}

/// A normalized menu term in the language of the Type dropdown.
pub(super) fn condition_label(term: &str) -> String {
    let query = iq::Query::parse(term, iq::Clock::default());
    match (query.types.as_slice(), query.type_ext.as_slice()) {
        ([], [ext]) => extension_label(ext),
        ([group], []) => type_label(*group).into_owned(),
        _ => term.to_owned(),
    }
}

pub(super) fn value(query: &str) -> Option<String> {
    let selected = iq::type_menu_terms(query);
    (!selected.is_empty()).then(|| {
        selected
            .iter()
            .map(|t| condition_label(t))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn checked_types_disappear_when_the_last_matching_file_is_removed() {
        let sort = arke_core::SortSpec::default();
        let mut model = DirModel::new("photos".into(), 1, sort);
        let image = Entry::new("scan.png", arke_core::EntryKind::File, 1, None, 0);
        model.set_snapshot(Arc::new(vec![image]), sort, true);
        let mut types = FolderTypes::default();
        let query = "type:image type:.png file: ext:png;jpg";
        let rows = types.choices(Some(&model), query);
        assert_eq!(rows.iter().filter(|row| row.selected).count(), 4);

        model.set_snapshot(Arc::default(), sort, true);
        let rows = types.choices(Some(&model), query);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].term.is_none());
        assert!(!rows[0].selected);
    }
}
