//! Finding the nodes that are at least a given size and age.

use crate::{NodeFlags, NodeId, TimeKind, Tree};

/// What a node must satisfy to match. A folder is judged as a whole: by its total size and by
/// the newest time anywhere inside it, so an old folder is one where nothing changed recently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Criteria {
    /// Smallest size that matches, in bytes (0 = any).
    pub min_size: u64,
    /// Compare allocated rather than logical sizes.
    pub allocated: bool,
    /// Match only nodes whose time of this kind is known and at or before this many seconds
    /// since the Unix epoch.
    pub not_after: Option<(TimeKind, i64)>,
}

/// How a node relates to the matches of a [`Criteria`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Membership {
    /// Neither a match nor related to one.
    Outside,
    /// Not a match itself, but something below it is.
    Contains,
    /// A match, or inside a matching folder.
    Inside,
}

/// The result of [`Tree::find_matches`].
#[derive(Debug, Clone, Default)]
pub struct Matches {
    states: Vec<u8>,
    /// Number of outermost matches: matching nodes that are not inside a matching folder.
    pub items: u64,
    /// Total size of the outermost matches, so nothing is counted twice.
    pub bytes: u64,
}

const OUTSIDE: u8 = 0;
const CONTAINS: u8 = 1;
const INSIDE: u8 = 2;
/// Removed from the tree, or below a removed node.
const DEAD: u8 = 3;

impl Matches {
    /// `None` for nodes inserted after the matches were computed.
    pub fn membership(&self, id: NodeId) -> Option<Membership> {
        self.states.get(id.index()).map(|&s| match s {
            INSIDE => Membership::Inside,
            CONTAINS => Membership::Contains,
            _ => Membership::Outside,
        })
    }
}

impl Tree {
    /// Classifies every node against `criteria`.
    pub fn find_matches(&self, criteria: &Criteria) -> Matches {
        let newest = criteria
            .not_after
            .map(|(kind, cutoff)| (self.newest_in_subtree(kind), cutoff));
        let matches = |i: usize| {
            let n = &self.nodes[i];
            let value = if criteria.allocated {
                n.allocated
            } else {
                n.size
            };
            value >= criteria.min_size
                && newest
                    .as_ref()
                    .is_none_or(|(times, cutoff)| times[i] > 0 && times[i] <= *cutoff)
        };

        let mut out = Matches {
            states: vec![OUTSIDE; self.nodes.len()],
            ..Matches::default()
        };
        // Parents come before their children, so a forward pass hands "inside" down.
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            let above = if i == 0 {
                OUTSIDE
            } else {
                out.states[n.parent as usize]
            };
            out.states[i] = if above == DEAD || n.flags.contains(NodeFlags::REMOVED) {
                DEAD
            } else if above == INSIDE {
                INSIDE
            } else if matches(i) {
                out.items += 1;
                out.bytes += if criteria.allocated {
                    n.allocated
                } else {
                    n.size
                };
                INSIDE
            } else {
                OUTSIDE
            };
        }
        // And a backward pass marks everything above a match.
        for i in (1..self.nodes.len()).rev() {
            let p = self.nodes[i].parent as usize;
            if matches!(out.states[i], INSIDE | CONTAINS) && out.states[p] == OUTSIDE {
                out.states[p] = CONTAINS;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::Entry;

    fn entry(name: &str, size: u64, mtime: i64, dir: bool) -> Entry {
        Entry {
            name: name.into(),
            size,
            allocated: size * 2,
            mtime,
            atime: 0,
            flags: if dir {
                NodeFlags::DIR
            } else {
                NodeFlags::empty()
            },
        }
    }

    /// root/{new.bin(900, t=5000), small-old(10, t=100),
    ///       archive/{a(400, t=100), b(300, t=200)}, mixed/{old(600, t=100), fresh(50, t=5000)}}
    fn sample() -> (Tree, [NodeId; 7]) {
        let mut t = Tree::new(Path::new("/r"));
        let mut subs = Vec::new();
        t.insert_listing(
            t.root(),
            &[
                entry("new.bin", 900, 5000, false),
                entry("small-old", 10, 100, false),
                entry("archive", 0, 50, true),
                entry("mixed", 0, 50, true),
            ],
            &mut subs,
        );
        let (archive, mixed) = (subs[0], subs[1]);
        t.insert_listing(
            archive,
            &[entry("a", 400, 100, false), entry("b", 300, 200, false)],
            &mut Vec::new(),
        );
        t.insert_listing(
            mixed,
            &[
                entry("old", 600, 100, false),
                entry("fresh", 50, 5000, false),
            ],
            &mut Vec::new(),
        );
        let find =
            |t: &Tree, parent, name: &str| t.children(parent).find(|&c| t.name(c) == name).unwrap();
        let ids = [
            find(&t, t.root(), "new.bin"),
            find(&t, t.root(), "small-old"),
            archive,
            find(&t, archive, "a"),
            mixed,
            find(&t, mixed, "old"),
            find(&t, mixed, "fresh"),
        ];
        (t, ids)
    }

    fn states(t: &Tree, m: &Matches, ids: &[NodeId]) -> Vec<Membership> {
        assert!(m.membership(t.root()).is_some());
        ids.iter().map(|&id| m.membership(id).unwrap()).collect()
    }

    #[test]
    fn big_and_old_matches_whole_folders() {
        use Membership::{Contains, Inside, Outside};
        let (t, ids) = sample();
        let m = t.find_matches(&Criteria {
            min_size: 500,
            allocated: false,
            not_after: Some((TimeKind::Modified, 1000)),
        });
        // `archive` (700, all old) matches as a whole, taking its smaller files with it;
        // `mixed` has a fresh file, so only the old file inside it matches.
        assert_eq!(
            states(&t, &m, &ids),
            [Outside, Outside, Inside, Inside, Contains, Inside, Outside]
        );
        assert_eq!(m.membership(t.root()), Some(Contains));
        assert_eq!((m.items, m.bytes), (2, 1300));
    }

    #[test]
    fn size_alone_and_allocated_sizes() {
        use Membership::Inside;
        let (t, ids) = sample();
        let by_size = |min_size, allocated| {
            t.find_matches(&Criteria {
                min_size,
                allocated,
                not_after: None,
            })
        };
        // Everything is inside the root, which is big enough itself.
        let m = by_size(500, false);
        assert!(states(&t, &m, &ids).iter().all(|&s| s == Inside));
        assert_eq!((m.items, m.bytes), (1, 2260));
        // Allocated sizes are doubled in the sample.
        assert_eq!(by_size(4000, false).items, 0);
        assert_eq!(by_size(4000, true).bytes, 4520);
    }

    #[test]
    fn removed_nodes_never_match() {
        let (mut t, ids) = sample();
        t.remove(ids[2]);
        let m = t.find_matches(&Criteria {
            min_size: 300,
            allocated: false,
            not_after: Some((TimeKind::Modified, 1000)),
        });
        assert_eq!(m.membership(ids[3]), Some(Membership::Outside));
        assert_eq!((m.items, m.bytes), (1, 600));
    }

    #[test]
    fn unknown_times_are_not_old() {
        let (t, _) = sample();
        let m = t.find_matches(&Criteria {
            min_size: 0,
            allocated: false,
            not_after: Some((TimeKind::Accessed, i64::MAX)),
        });
        assert_eq!(m.items, 0);
    }
}
