//! Narrowing the views down to items of at least a given size and age.

use std::time::{Duration, Instant, SystemTime};

use eframe::egui;
use tc_model::{Criteria, Matches, Membership, NodeId, TimeKind, Tree, format_count, format_size};

/// While a scan is changing the tree, the matches are recomputed at most this often.
const REBUILD_INTERVAL: Duration = Duration::from_millis(500);

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;
const SIZES: [(u64, &str); 7] = [
    (0, "Any size"),
    (MB, "1 MB or more"),
    (10 * MB, "10 MB or more"),
    (100 * MB, "100 MB or more"),
    (GB, "1 GB or more"),
    (10 * GB, "10 GB or more"),
    (100 * GB, "100 GB or more"),
];

const DAY: i64 = 86_400;
const AGES: [(i64, &str); 8] = [
    (0, "Any age"),
    (30 * DAY, "1 month"),
    (91 * DAY, "3 months"),
    (183 * DAY, "6 months"),
    (365 * DAY, "1 year"),
    (2 * 365 * DAY, "2 years"),
    (3 * 365 * DAY, "3 years"),
    (5 * 365 * DAY, "5 years"),
];

/// The size and age an item must have to be shown, and which nodes currently qualify.
#[derive(Debug)]
pub struct Filter {
    /// Smallest size shown, in bytes (0 = any).
    pub min_size: u64,
    /// Youngest age shown, in seconds (0 = any).
    pub min_age: i64,
    matches: Matches,
    /// Tree generation and settings `matches` was computed for.
    built: Option<(u64, Settings)>,
    built_at: Instant,
    /// Counts every change to `matches`; views keep it in their cache keys.
    stamp: u64,
}

/// (minimum size, minimum age, kind of time, allocated sizes).
type Settings = (u64, i64, TimeKind, bool);

impl Default for Filter {
    fn default() -> Self {
        Self::new()
    }
}

impl Filter {
    pub fn new() -> Self {
        Self {
            min_size: 0,
            min_age: 0,
            matches: Matches::default(),
            built: None,
            built_at: Instant::now(),
            stamp: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.min_size > 0 || self.min_age > 0
    }

    /// Forgets the matches of the previous tree; the settings stay.
    pub fn reset(&mut self) {
        if self.built.take().is_some() {
            self.matches = Matches::default();
            self.stamp += 1;
        }
    }

    /// Brings the matches up to date with `tree`. Call once per frame before drawing. Ages are
    /// measured by `kind`, sizes as allocated or logical.
    pub fn refresh(&mut self, tree: &Tree, kind: TimeKind, allocated: bool, scanning: bool) {
        if !self.is_active() {
            self.reset();
            return;
        }
        let settings = (self.min_size, self.min_age, kind, allocated);
        let want = (tree.generation(), settings);
        if self.built == Some(want) {
            return;
        }
        let same_settings = self.built.is_some_and(|b| b.1 == settings);
        if same_settings && scanning && self.built_at.elapsed() < REBUILD_INTERVAL {
            return;
        }
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        self.matches = tree.find_matches(&Criteria {
            min_size: self.min_size,
            allocated,
            not_after: (self.min_age > 0).then_some((kind, now - self.min_age)),
        });
        self.built = Some(want);
        self.built_at = Instant::now();
        self.stamp += 1;
    }

    /// Changes whenever any node's [`Filter::membership`] may have.
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    /// How `id` relates to what the filter shows. Everything is inside while no filter is set.
    pub fn membership(&self, id: NodeId) -> Membership {
        if self.built.is_none() {
            return Membership::Inside;
        }
        // Nodes inserted since the last refresh are shown until the next one judges them.
        self.matches.membership(id).unwrap_or(Membership::Inside)
    }

    /// Whether `id` is hidden from the table: no match, and nothing below it matches.
    pub fn hides(&self, id: NodeId) -> bool {
        self.membership(id) == Membership::Outside
    }

    /// The filter controls. `kind` is the time ages are measured by.
    pub fn ui(&mut self, ui: &mut egui::Ui, kind: TimeKind, allocated: bool) {
        ui.horizontal(|ui| {
            ui.label("Show only:");
            let label = |options: &[(u64, &'static str)], value: u64| {
                options
                    .iter()
                    .find(|o| o.0 == value)
                    .map_or("Custom", |o| o.1)
            };
            egui::ComboBox::from_id_salt("filter-size")
                .selected_text(label(&SIZES, self.min_size))
                .width(120.0)
                .show_ui(ui, |ui| {
                    for (size, text) in SIZES {
                        ui.selectable_value(&mut self.min_size, size, text);
                    }
                })
                .response
                .on_hover_text(if allocated {
                    "Smallest item to show, by space used on disk. A folder counts with \
                     everything in it."
                } else {
                    "Smallest item to show. A folder counts with everything in it."
                });
            let (verb, since) = match kind {
                TimeKind::Modified => ("not modified for", "last modified"),
                TimeKind::Accessed => ("not accessed for", "last read (approximately)"),
            };
            ui.label(verb);
            let ages = AGES.map(|(age, text)| (age as u64, text));
            egui::ComboBox::from_id_salt("filter-age")
                .selected_text(label(&ages, self.min_age as u64))
                .width(90.0)
                .show_ui(ui, |ui| {
                    for (age, text) in AGES {
                        ui.selectable_value(&mut self.min_age, age, text);
                    }
                })
                .response
                .on_hover_text(format!(
                    "How long ago an item must have been {since} to be shown. A folder is as \
                     old as the newest file in it, so an old folder is one where nothing \
                     changed since.\nThe Color setting picks between modified and accessed \
                     times."
                ));
            if !self.is_active() {
                return;
            }
            if ui.button("Clear").clicked() {
                self.min_size = 0;
                self.min_age = 0;
            }
            if self.built.is_some() {
                ui.separator();
                let m = &self.matches;
                ui.label(if m.items == 0 {
                    "Nothing matches".to_owned()
                } else {
                    format!(
                        "{} in {} matching {}",
                        format_size(m.bytes),
                        format_count(m.items),
                        if m.items == 1 { "item" } else { "items" }
                    )
                })
                .on_hover_text(
                    "A matching folder counts once, with everything in it. Folders that only \
                     contain matches are shown dimmed.",
                );
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tc_model::{Entry, NodeFlags};

    use super::*;

    #[test]
    fn inactive_filter_shows_everything() {
        let mut tree = Tree::new(Path::new("/r"));
        let old = Entry {
            name: "old.iso".into(),
            size: 5 * GB,
            allocated: 5 * GB,
            mtime: 1_000_000_000,
            atime: 0,
            flags: NodeFlags::empty(),
        };
        let small = Entry {
            name: "note.txt".into(),
            size: 10,
            // Newer than any test run, so the folder as a whole is not old.
            mtime: 4_000_000_000,
            ..old.clone()
        };
        tree.insert_listing(tree.root(), &[old, small], &mut Vec::new());
        let [small, old] = [0, 1].map(|i| tree.children(tree.root()).nth(i).unwrap());

        let mut f = Filter::new();
        f.refresh(&tree, TimeKind::Modified, false, false);
        assert!(!f.hides(small) && !f.hides(old));
        assert_eq!(f.stamp(), 0);

        f.min_size = GB;
        f.min_age = 365 * DAY;
        f.refresh(&tree, TimeKind::Modified, false, false);
        assert!(f.hides(small));
        assert_eq!(f.membership(old), Membership::Inside);
        assert_eq!(f.membership(tree.root()), Membership::Contains);
        let stamp = f.stamp();
        f.refresh(&tree, TimeKind::Modified, false, false);
        assert_eq!(
            f.stamp(),
            stamp,
            "nothing changed, so views keep their caches"
        );

        // No access times were recorded, so nothing is known to be old by them.
        f.refresh(&tree, TimeKind::Accessed, false, false);
        assert!(f.hides(old));

        f.min_size = 0;
        f.min_age = 0;
        f.refresh(&tree, TimeKind::Modified, false, false);
        assert!(!f.hides(small));
        assert!(f.stamp() > stamp);
    }
}
