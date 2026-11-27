//! Colouring the charts by age: how long ago something was last modified (or read), instead of
//! by file type.

use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{self, Color32, Sense};
use tc_model::{Membership, NodeId, TimeKind, Tree};

use crate::filter::Filter;
use crate::platform::format_time;

/// While a scan is changing the tree, the rolled-up times are recomputed at most this often.
const REBUILD_INTERVAL: Duration = Duration::from_millis(500);

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;
const YEAR: i64 = 365 * DAY + DAY / 4;

/// Colour stops of the ramp, as a position between its bright (0) and grey (1) end. Positions
/// are on the logarithm of the age, so with the default range a day, a week, a month and a
/// year are all told apart.
const RAMP: [(f32, [u8; 3]); 7] = [
    (0.0, [255, 236, 90]),
    (0.25, [255, 176, 52]),
    (0.44, [242, 112, 62]),
    (0.68, [200, 72, 118]),
    (0.77, [140, 72, 150]),
    (0.91, [92, 80, 116]),
    (1.0, [68, 68, 68]),
];

/// Ages the bright end of the ramp can be set to.
const BRIGHT_ENDS: [(i64, &str); 6] = [
    (HOUR, "1 hour"),
    (DAY, "1 day"),
    (7 * DAY, "1 week"),
    (30 * DAY, "1 month"),
    (YEAR / 4, "3 months"),
    (YEAR, "1 year"),
];

/// Ages the grey end of the ramp can be set to.
const GREY_ENDS: [(i64, &str); 8] = [
    (7 * DAY, "1 week"),
    (30 * DAY, "1 month"),
    (YEAR / 2, "6 months"),
    (YEAR, "1 year"),
    (2 * YEAR, "2 years"),
    (6 * YEAR, "6 years"),
    (10 * YEAR, "10 years"),
    (20 * YEAR, "20 years"),
];

/// The ages, in seconds, at which the ramp is fully bright and fully grey.
pub type Range = [i64; 2];

const DEFAULT_RANGE: Range = [DAY, 6 * YEAR];

/// What the fill colour of a chart cell stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ColorMode {
    /// Files by extension, folders by depth or branch.
    Kind,
    /// By time since the last modification.
    Modified,
    /// By time since the last access, as far as the file system recorded it.
    Accessed,
}

impl ColorMode {
    pub fn label(self) -> &'static str {
        match self {
            ColorMode::Kind => "File type",
            ColorMode::Modified => "Last modified",
            ColorMode::Accessed => "Last accessed (approx.)",
        }
    }

    fn time_kind(self) -> Option<TimeKind> {
        match self {
            ColorMode::Kind => None,
            ColorMode::Modified => Some(TimeKind::Modified),
            ColorMode::Accessed => Some(TimeKind::Accessed),
        }
    }
}

/// How the charts measure, colour and filter nodes.
#[derive(Debug, Clone, Copy)]
pub struct ChartStyle<'a> {
    /// Size cells by space allocated on disk rather than by logical size.
    pub allocated: bool,
    pub coloring: &'a Coloring,
    pub filter: &'a Filter,
}

impl ChartStyle<'_> {
    pub fn key(&self) -> ColorKey {
        ColorKey {
            look: (self.coloring.mode, self.coloring.range),
            data: (self.coloring.built.map_or(0, |b| b.0), self.filter.stamp()),
        }
    }

    /// Fades `fill` towards the background `bg` if the filter leaves `id` out.
    pub fn dim(&self, id: NodeId, fill: Color32, bg: Color32) -> Color32 {
        if self.filter.membership(id) == Membership::Inside {
            return fill;
        }
        let mix = |a: u8, b: u8| (f32::from(a) * 0.16 + f32::from(b) * 0.84) as u8;
        Color32::from_rgb(
            mix(fill.r(), bg.r()),
            mix(fill.g(), bg.g()),
            mix(fill.b(), bg.b()),
        )
    }

    /// Colour for a label on the cell of `id`, which is filled with `fill`. `default` is the
    /// usual text colour on type colours.
    pub fn text(&self, id: NodeId, fill: Color32, default: Color32) -> Color32 {
        if self.filter.membership(id) != Membership::Inside {
            // Readable, but as quiet as the cell.
            text_on(fill).gamma_multiply(0.45)
        } else if self.coloring.by_age() {
            // Age colours run from bright to dark, so no single text colour fits.
            text_on(fill)
        } else {
            default
        }
    }
}

/// Part of a chart's cache key: changes whenever the colours may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColorKey {
    /// What the user chose. A change here is a different view, drawn at once.
    pub look: (ColorMode, Range),
    /// Generations of the per-node data behind the colours, which follow the tree's.
    pub data: (u64, u64),
}

/// The colour mode, plus the per-node times the age modes need.
#[derive(Debug)]
pub struct Coloring {
    pub mode: ColorMode,
    /// Where the ramp starts and ends.
    pub range: Range,
    /// Newest time in each node's subtree, by node index. Empty in [`ColorMode::Kind`].
    newest: Vec<i64>,
    /// Tree generation and kind of time `newest` was computed for.
    built: Option<(u64, TimeKind)>,
    built_at: Instant,
    /// The time ages are measured from, fixed when `newest` is computed so colours are stable
    /// between rebuilds.
    now: i64,
}

impl Default for Coloring {
    fn default() -> Self {
        Self::new()
    }
}

impl Coloring {
    pub fn new() -> Self {
        Self {
            mode: ColorMode::Kind,
            range: DEFAULT_RANGE,
            newest: Vec::new(),
            built: None,
            built_at: Instant::now(),
            now: 0,
        }
    }

    /// Forgets the times of the previous tree.
    pub fn reset(&mut self) {
        self.newest = Vec::new();
        self.built = None;
    }

    /// Brings the rolled-up times up to date with `tree`. Call once per frame before drawing.
    pub fn refresh(&mut self, tree: &Tree, scanning: bool) {
        let Some(kind) = self.mode.time_kind() else {
            self.reset();
            return;
        };
        let want = (tree.generation(), kind);
        if self.built == Some(want) {
            return;
        }
        let same_kind = self.built.is_some_and(|b| b.1 == kind);
        if same_kind && scanning && self.built_at.elapsed() < REBUILD_INTERVAL {
            return;
        }
        self.newest = tree.newest_in_subtree(kind);
        self.now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        self.built = Some(want);
        self.built_at = Instant::now();
    }

    /// The time ages are measured by: modification unless colouring by access.
    pub fn time_kind(&self) -> TimeKind {
        self.mode.time_kind().unwrap_or(TimeKind::Modified)
    }

    /// Whether cells are coloured by age rather than by type.
    pub fn by_age(&self) -> bool {
        self.mode != ColorMode::Kind
    }

    /// The time `id` is coloured by: its own for a file, the newest below it for a folder.
    /// `None` in [`ColorMode::Kind`], `Some(0)` if the time is unknown.
    fn time(&self, tree: &Tree, id: NodeId) -> Option<i64> {
        let kind = self.mode.time_kind()?;
        Some(match self.newest.get(id.index()) {
            Some(&t) => t,
            // Inserted since the last refresh; its own time will do until the next one.
            None => tree.node(id).time(kind),
        })
    }

    /// Fill colour of `id` in an age mode, or `None` in [`ColorMode::Kind`].
    pub fn fill(&self, tree: &Tree, id: NodeId, dark: bool) -> Option<Color32> {
        let t = self.time(tree, id)?;
        Some(if t <= 0 {
            unknown_color(dark)
        } else {
            age_color(self.now - t, self.range)
        })
    }

    /// Tooltip line saying what `id` is coloured by, or `None` in [`ColorMode::Kind`].
    pub fn describe(&self, tree: &Tree, id: NodeId) -> Option<String> {
        let t = self.time(tree, id)?;
        let what = match (self.mode, tree.node(id).is_dir()) {
            (ColorMode::Accessed, false) => "Last accessed (approx.)",
            (ColorMode::Accessed, true) => "Newest access inside (approx.)",
            (_, false) => "Modified",
            (_, true) => "Newest change inside",
        };
        Some(if t <= 0 {
            format!("{what}: unknown")
        } else {
            format!("{what}: {} ({})", format_time(t), format_age(self.now - t))
        })
    }

    /// A strip explaining the age colours, with the ends of the ramp to adjust.
    /// `access_tracking` is whether the system records access times, if known.
    pub fn legend(&mut self, ui: &mut egui::Ui, access_tracking: Option<bool>) {
        if !self.by_age() {
            return;
        }
        let subject = if self.mode == ColorMode::Accessed {
            "read"
        } else {
            "modified"
        };
        ui.horizontal(|ui| {
            let [bright, grey] = self.range;
            end_picker(ui, "ramp-bright", &mut self.range[0], &BRIGHT_ENDS, |age| {
                age < grey
            })
            .on_hover_text(format!(
                "Anything {subject} more recently than this gets the brightest colour."
            ));
            let (rect, response) = ui.allocate_exact_size(egui::vec2(120.0, 10.0), Sense::hover());
            let painter = ui.painter_at(rect);
            let steps = rect.width() as usize;
            for i in 0..steps {
                let x = rect.left() + i as f32;
                painter.rect_filled(
                    egui::Rect::from_min_max(
                        egui::pos2(x, rect.top()),
                        egui::pos2(x + 1.0, rect.bottom()),
                    ),
                    0.0,
                    ramp_color(i as f32 / (steps - 1).max(1) as f32),
                );
            }
            let mut help = format!(
                "Bright: {subject} recently. Grey: not {subject} for a long time. Pick the \
                 ages at both ends to spread the colours over the period you care about.\n\
                 The scale is logarithmic, so recent ages get more of it.\n\
                 A folder takes the colour of the newest file inside it."
            );
            if self.mode == ColorMode::Accessed {
                help.push_str(
                    "\n\nAccess times are approximate. The file system records them up to an \
                     hour late, and virus scanners, indexers and backups count as reads too.",
                );
            }
            response.on_hover_text(help);
            end_picker(ui, "ramp-grey", &mut self.range[1], &GREY_ENDS, |age| {
                age > bright
            })
            .on_hover_text(format!(
                "Anything not {subject} for this long or longer is dark grey."
            ));
            if self.range != DEFAULT_RANGE && ui.small_button("Reset").clicked() {
                self.range = DEFAULT_RANGE;
            }
            if self.mode == ColorMode::Accessed && access_tracking == Some(false) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "⚠ Access times are not being recorded",
                )
                .on_hover_text(
                    "Windows is set not to update last-access times on this PC, so these \
                     colours show when recording stopped, not when files were last read.\n\n\
                     To turn it on, run as administrator:\n\
                     fsutil behavior set disablelastaccess 0\n\n\
                     Only reads after that are recorded.",
                );
            }
        });
    }
}

/// A drop-down for one end of the ramp. Options that `allowed` rejects (they would cross the
/// other end) are disabled.
fn end_picker(
    ui: &mut egui::Ui,
    salt: &str,
    value: &mut i64,
    options: &[(i64, &'static str)],
    allowed: impl Fn(i64) -> bool,
) -> egui::Response {
    let current = options
        .iter()
        .find(|o| o.0 == *value)
        .map_or("Custom", |o| o.1);
    egui::ComboBox::from_id_salt(salt)
        .selected_text(current)
        .width(72.0)
        .show_ui(ui, |ui| {
            for &(age, text) in options {
                ui.add_enabled_ui(allowed(age), |ui| {
                    ui.selectable_value(value, age, text);
                });
            }
        })
        .response
}

/// Colour at position `f` of the ramp, from 0 (bright) to 1 (grey).
fn ramp_color(f: f32) -> Color32 {
    let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    if f <= 0.0 {
        return rgb(RAMP[0].1);
    }
    for pair in RAMP.windows(2) {
        let ((f0, c0), (f1, c1)) = (pair[0], pair[1]);
        if f <= f1 {
            let t = (f - f0) / (f1 - f0);
            let mix =
                |i: usize| (f32::from(c0[i]) + (f32::from(c1[i]) - f32::from(c0[i])) * t) as u8;
            return Color32::from_rgb(mix(0), mix(1), mix(2));
        }
    }
    rgb(RAMP[RAMP.len() - 1].1)
}

/// Colour for something last touched `age` seconds ago, on a ramp spanning `range`.
pub fn age_color(age: i64, range: Range) -> Color32 {
    let ln = |secs: i64| (secs.max(1) as f64).ln();
    let (bright, grey) = (ln(range[0]), ln(range[1]));
    if grey <= bright {
        return ramp_color(if ln(age) <= bright { 0.0 } else { 1.0 });
    }
    ramp_color(((ln(age) - bright) / (grey - bright)) as f32)
}

/// Colour for nodes without a usable time, set apart from the ramp's grey end.
fn unknown_color(dark: bool) -> Color32 {
    Color32::from_gray(if dark { 36 } else { 225 })
}

/// A text colour that is readable on `fill`.
pub fn text_on(fill: Color32) -> Color32 {
    let luma =
        0.299 * f32::from(fill.r()) + 0.587 * f32::from(fill.g()) + 0.114 * f32::from(fill.b());
    Color32::from_gray(if luma > 140.0 { 20 } else { 235 })
}

/// A rough, readable age such as "3 months ago".
fn format_age(secs: i64) -> String {
    let plural = |n: i64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    let days = secs / 86_400;
    match days {
        ..=0 => "today".into(),
        1..=13 => plural(days, "day"),
        14..=59 => plural(days / 7, "week"),
        60..=729 => plural(days / 30, "month"),
        _ => plural(days / 365, "year"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use tc_model::{Entry, NodeFlags};

    use super::*;

    #[test]
    fn ramp_runs_from_bright_to_grey() {
        let r = DEFAULT_RANGE;
        assert_eq!(age_color(0, r), Color32::from_rgb(255, 236, 90));
        assert_eq!(
            age_color(-50, r),
            age_color(0, r),
            "clock skew counts as new"
        );
        assert_eq!(age_color(20 * YEAR, r), Color32::from_gray(68));
        // Brightness falls steadily with age.
        let luma = |age: i64| {
            let c = age_color(age, r);
            u32::from(c.r()) + u32::from(c.g()) + u32::from(c.b())
        };
        let ages = [DAY, 3 * DAY, 20 * DAY, 90 * DAY, YEAR, 2 * YEAR, 5 * YEAR];
        assert!(ages.windows(2).all(|w| luma(w[0]) > luma(w[1])));
    }

    #[test]
    fn ramp_follows_the_chosen_range() {
        // A short range spends the whole ramp on the last month.
        let short = [HOUR, 30 * DAY];
        assert_eq!(age_color(30 * DAY, short), Color32::from_gray(68));
        assert_eq!(age_color(HOUR, short), age_color(0, DEFAULT_RANGE));
        assert_ne!(age_color(DAY, short), age_color(DAY, DEFAULT_RANGE));
        // A long one still tells five years from twenty.
        let long = [YEAR, 20 * YEAR];
        assert_ne!(age_color(5 * YEAR, long), age_color(20 * YEAR, long));
        // Every offered end leaves at least one valid choice for the other.
        assert!(BRIGHT_ENDS[0].0 < GREY_ENDS[0].0);
        assert!(BRIGHT_ENDS[BRIGHT_ENDS.len() - 1].0 < GREY_ENDS[GREY_ENDS.len() - 1].0);
        assert!(BRIGHT_ENDS.iter().any(|e| e.0 == DEFAULT_RANGE[0]));
        assert!(GREY_ENDS.iter().any(|e| e.0 == DEFAULT_RANGE[1]));
    }

    #[test]
    fn ages_read_naturally() {
        assert_eq!(format_age(3_600), "today");
        assert_eq!(format_age(86_400), "1 day ago");
        assert_eq!(format_age(21 * 86_400), "3 weeks ago");
        assert_eq!(format_age(100 * 86_400), "3 months ago");
        assert_eq!(format_age(800 * 86_400), "2 years ago");
    }

    #[test]
    fn folders_take_the_newest_time_inside() {
        let entry = |name: &str, mtime, flags| Entry {
            name: name.into(),
            size: 1,
            allocated: 1,
            mtime,
            atime: 0,
            flags,
        };
        let mut tree = Tree::new(Path::new("/r"));
        let mut subs = Vec::new();
        tree.insert_listing(
            tree.root(),
            &[entry("sub", 1_000, NodeFlags::DIR)],
            &mut subs,
        );
        let sub = subs[0];
        tree.insert_listing(
            sub,
            &[entry("f", 1_700_000_000, NodeFlags::empty())],
            &mut Vec::new(),
        );

        let mut c = Coloring::new();
        assert_eq!(c.fill(&tree, sub, true), None, "type colours by default");
        c.mode = ColorMode::Modified;
        c.refresh(&tree, false);
        assert_eq!(c.time(&tree, sub), Some(1_700_000_000));
        assert!(
            c.describe(&tree, sub)
                .unwrap()
                .starts_with("Newest change inside: ")
        );
        // No access times were recorded, which is not the same as very old.
        c.mode = ColorMode::Accessed;
        c.refresh(&tree, false);
        assert_eq!(c.fill(&tree, sub, true), Some(unknown_color(true)));
    }
}
