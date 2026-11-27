//! Sunburst layout: the tree as concentric rings of arcs.
//!
//! The layout root is the centre; its children form the first ring, their children the second,
//! and so on. Each arc's angular span is its share of its parent's span. Angles are returned as
//! fractions of a full turn in `0.0..=1.0` and depths as ring numbers, so the caller picks the
//! radii and the starting angle.

use tc_model::{NodeId, Tree};

/// One arc of the layout.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Arc {
    pub id: NodeId,
    /// Start of the arc as a fraction of a full turn.
    pub start: f32,
    /// End of the arc as a fraction of a full turn (`end > start`).
    pub end: f32,
    /// Ring number; the layout root's children are 1.
    pub depth: u32,
    pub is_dir: bool,
}

impl Arc {
    pub fn span(&self) -> f32 {
        self.end - self.start
    }

    pub fn contains(&self, fraction: f32) -> bool {
        fraction >= self.start && fraction < self.end
    }
}

/// Options for [`layout`].
#[derive(Debug, Clone, Copy)]
pub struct LayoutOptions {
    /// Use allocated size instead of logical size.
    pub allocated: bool,
    /// Number of rings below the root.
    pub max_depth: u32,
    /// Arcs narrower than this fraction of a full turn are not drawn; they still take up their
    /// share, so the arcs that are drawn keep their true angles.
    pub min_span: f32,
    /// Stop after this many arcs.
    pub max_arcs: usize,
    /// Stop after examining this many children in total.
    pub max_visits: usize,
}

impl Default for LayoutOptions {
    fn default() -> Self {
        Self {
            allocated: false,
            max_depth: 6,
            min_span: 0.001,
            max_arcs: 20_000,
            max_visits: 300_000,
        }
    }
}

/// Lays out the subtree under `root`. Parents come before their children, and the children of
/// a folder are ordered largest first, clockwise from the parent's start.
pub fn layout(tree: &Tree, root: NodeId, opts: &LayoutOptions) -> Vec<Arc> {
    let mut arcs = Vec::new();
    let mut visits = 0usize;
    let weight = |c: NodeId| {
        if opts.allocated {
            tree.node(c).allocated()
        } else {
            tree.node(c).size()
        }
    };
    // Breadth-first, so when a limit is reached the inner rings are complete.
    let mut queue = std::collections::VecDeque::from([(root, 0.0f32, 1.0f32, 0u32)]);
    while let Some((id, start, end, depth)) = queue.pop_front() {
        if depth >= opts.max_depth || arcs.len() >= opts.max_arcs || visits >= opts.max_visits {
            continue;
        }
        let total = weight(id);
        if total == 0 {
            continue;
        }
        let mut children: Vec<(NodeId, u64)> = tree
            .children(id)
            .map(|c| {
                visits += 1;
                (c, weight(c))
            })
            .filter(|&(_, w)| w > 0)
            .collect();
        children.sort_by_key(|&(_, w)| std::cmp::Reverse(w));
        let scale = f64::from(end - start) / total as f64;
        let mut acc = 0u64;
        for (c, w) in children {
            // Positions come from the running sum so rounding never accumulates.
            let a = start + (acc as f64 * scale) as f32;
            acc += w;
            let b = start + (acc as f64 * scale) as f32;
            if b - a < opts.min_span {
                // Sorted largest first, so every remaining sibling is too narrow as well.
                break;
            }
            let is_dir = tree.node(c).is_dir();
            arcs.push(Arc {
                id: c,
                start: a,
                end: b,
                depth: depth + 1,
                is_dir,
            });
            if is_dir && tree.node(c).has_children() {
                queue.push_back((c, a, b, depth + 1));
            }
            if arcs.len() >= opts.max_arcs {
                break;
            }
        }
    }
    arcs
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tc_model::{Entry, NodeFlags};

    use super::*;

    fn file(n: &str, s: u64) -> Entry {
        Entry {
            name: n.into(),
            size: s,
            allocated: s,
            mtime: 0,
            atime: 0,
            flags: NodeFlags::empty(),
        }
    }

    fn dir(n: &str) -> Entry {
        Entry {
            name: n.into(),
            size: 0,
            allocated: 0,
            mtime: 0,
            atime: 0,
            flags: NodeFlags::DIR,
        }
    }

    fn approx(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    #[test]
    fn spans_are_proportional_and_nested() {
        let mut t = Tree::new(Path::new("/r"));
        let mut subs = Vec::new();
        t.insert_listing(t.root(), &[file("a", 100), dir("sub")], &mut subs);
        t.insert_listing(subs[0], &[file("b", 200), file("c", 100)], &mut Vec::new());

        let arcs = layout(&t, t.root(), &LayoutOptions::default());
        assert_eq!(arcs.len(), 4);
        // "sub" (300) comes first and takes three quarters.
        let sub = arcs[0];
        assert!(sub.is_dir && sub.depth == 1);
        assert!(approx(sub.start, 0.0) && approx(sub.end, 0.75));
        assert!(approx(arcs[1].start, 0.75) && approx(arcs[1].end, 1.0));
        let inner: Vec<_> = arcs.iter().filter(|a| a.depth == 2).collect();
        assert_eq!(inner.len(), 2);
        assert!(approx(inner[0].span(), 0.5) && approx(inner[1].span(), 0.25));
        assert!(
            inner
                .iter()
                .all(|a| a.start >= sub.start && a.end <= sub.end + 1e-6)
        );
    }

    #[test]
    fn narrow_arcs_are_skipped_but_keep_their_share() {
        let mut t = Tree::new(Path::new("/r"));
        let mut entries = vec![file("big", 1_000_000)];
        entries.extend((0..10_000).map(|i| file(&format!("tiny{i}"), 100)));
        t.insert_listing(t.root(), &entries, &mut Vec::new());

        let arcs = layout(&t, t.root(), &LayoutOptions::default());
        assert_eq!(arcs.len(), 1);
        assert!(approx(arcs[0].span(), 0.5), "span {}", arcs[0].span());
    }

    #[test]
    fn depth_is_limited() {
        let mut t = Tree::new(Path::new("/r"));
        let mut parent = t.root();
        for i in 0..10 {
            let mut subs = Vec::new();
            t.insert_listing(parent, &[dir(&format!("d{i}")), file("f", 10)], &mut subs);
            parent = subs[0];
        }
        let opts = LayoutOptions {
            max_depth: 3,
            ..Default::default()
        };
        let arcs = layout(&t, t.root(), &opts);
        assert_eq!(arcs.iter().map(|a| a.depth).max(), Some(3));
    }
}
