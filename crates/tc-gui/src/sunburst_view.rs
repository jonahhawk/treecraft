//! Sunburst panel: paints the selected folder as concentric rings of arcs.

use std::collections::HashMap;
use std::f32::consts::{FRAC_PI_2, PI, TAU};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Color32, Pos2, Sense, Shape, Stroke, Vec2,
    ecolor::Hsva,
    epaint::{Mesh, PathShape, TextShape},
};
use tc_analysis::sunburst::{Arc, LayoutOptions, layout};
use tc_model::{NodeId, Tree, format_size};

use crate::app::Action;
use crate::coloring::{ChartStyle, ColorKey};
use crate::treemap_view::{darken, node_color, value};

const REBUILD_INTERVAL: Duration = Duration::from_millis(500);
/// Rings are at least this wide, so a small panel shows fewer of them.
const MIN_RING_WIDTH: f32 = 22.0;
const MAX_RINGS: u32 = 8;
/// Arcs are drawn as straight segments about this long on their outer edge.
const SEGMENT_PX: f32 = 3.0;

/// Where the rings are on screen.
#[derive(Debug, Clone, Copy, Default)]
struct Geometry {
    center: Pos2,
    /// Radius of the centre disc, which stands for the layout root.
    hole: f32,
    ring: f32,
    rings: u32,
}

impl Geometry {
    fn new(rect: egui::Rect) -> Self {
        let outer = (rect.width().min(rect.height()) / 2.0 - 8.0).max(0.0);
        let hole = (outer * 0.18).max(24.0).min(outer);
        let rings = (((outer - hole) / MIN_RING_WIDTH) as u32).clamp(1, MAX_RINGS);
        Self {
            center: rect.center(),
            hole,
            ring: (outer - hole) / rings as f32,
            rings,
        }
    }

    fn outer(&self) -> f32 {
        self.hole + self.ring * self.rings as f32
    }

    /// Inner and outer radius of ring `depth` (1-based).
    fn radii(&self, depth: u32) -> (f32, f32) {
        let inner = self.hole + self.ring * (depth - 1) as f32;
        (inner, inner + self.ring)
    }

    /// Screen point at `fraction` of a turn (clockwise from 12 o'clock) and radius `r`.
    fn point(&self, fraction: f32, r: f32) -> Pos2 {
        let a = fraction * TAU - FRAC_PI_2;
        self.center + Vec2::new(a.cos(), a.sin()) * r
    }

    /// Outline of an arc: the outer edge clockwise, then the inner edge back.
    fn outline(&self, arc: &Arc) -> Vec<Pos2> {
        let (inner, outer) = self.radii(arc.depth);
        let n = segments(arc, outer);
        let mut pts = Vec::with_capacity(2 * (n + 1));
        for i in 0..=n {
            pts.push(self.point(arc.start + arc.span() * i as f32 / n as f32, outer));
        }
        for i in (0..=n).rev() {
            pts.push(self.point(arc.start + arc.span() * i as f32 / n as f32, inner));
        }
        pts
    }
}

fn segments(arc: &Arc, outer: f32) -> usize {
    ((arc.span() * TAU * outer / SEGMENT_PX).ceil() as usize).clamp(1, 512)
}

/// What the pointer is over.
#[derive(Debug, Clone, Copy)]
enum Hit {
    Center,
    Arc(Arc),
}

#[derive(Debug)]
pub struct SunburstView {
    arcs: Vec<Arc>,
    geometry: Geometry,
    /// All filled arcs as one mesh, plus their outlines, built with the layout so a frame only
    /// re-submits them.
    mesh: std::sync::Arc<Mesh>,
    outlines: Vec<Shape>,
    /// Arc index, name and text colour of arcs wide enough for a label.
    labels: Vec<(usize, String, Color32)>,
    /// (tree generation, root, panel rect, allocated, dark mode, colouring) of the current
    /// layout.
    key: Option<(u64, NodeId, [i32; 4], bool, bool, ColorKey)>,
    built_at: Instant,
}

impl Default for SunburstView {
    fn default() -> Self {
        Self::new()
    }
}

impl SunburstView {
    pub fn new() -> Self {
        Self {
            arcs: Vec::new(),
            geometry: Geometry::default(),
            mesh: Default::default(),
            outlines: Vec::new(),
            labels: Vec::new(),
            key: None,
            built_at: Instant::now(),
        }
    }

    pub fn reset(&mut self) {
        self.arcs.clear();
        self.mesh = Default::default();
        self.outlines.clear();
        self.labels.clear();
        self.key = None;
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        tree: &Tree,
        root: NodeId,
        selected: Option<NodeId>,
        style: ChartStyle<'_>,
        actions: &mut Vec<Action>,
    ) {
        let ChartStyle {
            allocated,
            coloring,
            ..
        } = style;
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::click());
        let dark = ui.visuals().dark_mode;
        let bg = ui.visuals().extreme_bg_color;
        let r = [
            rect.left() as i32,
            rect.top() as i32,
            rect.width() as i32,
            rect.height() as i32,
        ];
        let colors = style.key();
        let key = (tree.generation(), root, r, allocated, dark, colors);
        // The data behind the colours follows the tree; only the chosen look makes a new view.
        let same_view = self.key.is_some_and(|k| {
            (k.1, k.2, k.3, k.4, k.5.look) == (root, r, allocated, dark, colors.look)
        });
        // While a scan is changing the tree, relayout at most every REBUILD_INTERVAL.
        if self.key != Some(key) && (!same_view || self.built_at.elapsed() >= REBUILD_INTERVAL) {
            self.rebuild(tree, root, rect, style, dark, bg);
            self.key = Some(key);
            self.built_at = Instant::now();
        }

        let g = self.geometry;
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, bg);
        painter.add(Shape::mesh(self.mesh.clone()));
        painter.extend(self.outlines.iter().cloned());

        let text_color = if dark {
            Color32::from_gray(235)
        } else {
            Color32::from_gray(20)
        };
        let font = egui::FontId::proportional(11.0);
        for (i, name, label_color) in &self.labels {
            // Age colours run from bright to dark, so labels there get a per-arc colour.
            let text_color = *label_color;
            let arc = &self.arcs[*i];
            let (inner, outer) = g.radii(arc.depth);
            let mid_r = (inner + outer) / 2.0;
            let galley = painter.layout_no_wrap(name.clone(), font.clone(), text_color);
            let fits = galley.size().x + 6.0 <= arc.span() * TAU * mid_r
                && galley.size().y + 2.0 <= g.ring;
            if !fits {
                continue;
            }
            let mid = (arc.start + arc.end) / 2.0;
            // On the lower half the text runs counter-clockwise, so it is never upside down.
            let flip = mid > 0.25 && mid < 0.75;
            let width = galley.size().x;
            // Bend the text along the ring: each glyph sits at its offset along the arc, turned
            // to face outwards (or inwards when flipped).
            for placed in &galley.rows {
                for glyph in &placed.row.glyphs {
                    if glyph.chr.is_whitespace() {
                        continue;
                    }
                    let along =
                        placed.pos.x + glyph.pos.x + glyph.advance_width / 2.0 - width / 2.0;
                    let turn = along / (TAU * mid_r);
                    let f = if flip { mid - turn } else { mid + turn };
                    let angle = if flip { f * TAU + PI } else { f * TAU };
                    let ch =
                        painter.layout_no_wrap(glyph.chr.to_string(), font.clone(), text_color);
                    let pos = g.point(f, mid_r) - ch.size() / 2.0;
                    painter.add(
                        TextShape::new(pos, ch, text_color)
                            .with_angle_and_anchor(angle, egui::Align2::CENTER_CENTER),
                    );
                }
            }
        }

        // Centre disc: the folder being shown.
        let root_size = value(tree, root, allocated);
        painter.circle_filled(g.center, g.hole - 1.0, ui.visuals().faint_bg_color);
        let name = tree.name(root).to_string_lossy().into_owned();
        let name = if name.is_empty() {
            tree.path(root).display().to_string()
        } else {
            name
        };
        painter.text(
            g.center - Vec2::new(0.0, 7.0),
            egui::Align2::CENTER_CENTER,
            elide(&name, (g.hole * 2.0 / 6.5) as usize),
            font.clone(),
            text_color,
        );
        painter.text(
            g.center + Vec2::new(0.0, 7.0),
            egui::Align2::CENTER_CENTER,
            format_size(root_size),
            font.clone(),
            ui.visuals().weak_text_color(),
        );

        if let Some(arc) = selected.and_then(|s| self.arcs.iter().find(|a| a.id == s)) {
            painter.add(PathShape::closed_line(
                g.outline(arc),
                Stroke::new(2.0, Color32::YELLOW),
            ));
        }

        let hovered = response.hover_pos().and_then(|p| self.hit(p));
        match hovered {
            Some(Hit::Arc(arc)) => {
                painter.add(PathShape::closed_line(
                    g.outline(&arc),
                    Stroke::new(2.0, Color32::WHITE),
                ));
                let size = value(tree, arc.id, allocated);
                let pct = if root_size == 0 {
                    0.0
                } else {
                    size as f64 * 100.0 / root_size as f64
                };
                let path = tree.path(arc.id);
                let age = coloring.describe(tree, arc.id);
                response.clone().on_hover_ui_at_pointer(|ui| {
                    ui.label(path.display().to_string());
                    ui.label(format!("{}  ({pct:.1} % of view)", format_size(size)));
                    if let Some(age) = age {
                        ui.label(age);
                    }
                });
                if response.double_clicked() {
                    // Drill into the folder, or into the folder containing the file.
                    let target = if arc.is_dir {
                        arc.id
                    } else {
                        tree.parent(arc.id).unwrap_or(arc.id)
                    };
                    actions.push(Action::Navigate(target));
                } else if response.clicked() {
                    actions.push(Action::Reveal(arc.id));
                }
                let id = arc.id;
                response.context_menu(|ui| crate::tree_view::context_menu(ui, tree, id, actions));
            }
            Some(Hit::Center) => {
                let parent = tree.parent(root);
                response.clone().on_hover_ui_at_pointer(|ui| {
                    ui.label(tree.path(root).display().to_string());
                    if parent.is_some() {
                        ui.weak("Click to go up");
                    }
                });
                if let Some(parent) = parent.filter(|_| response.clicked()) {
                    actions.push(Action::Navigate(parent));
                }
            }
            None => {}
        }
        if self.arcs.is_empty() {
            painter.text(
                rect.center() + Vec2::new(0.0, g.hole + 16.0),
                egui::Align2::CENTER_CENTER,
                "Nothing to show",
                font,
                ui.visuals().weak_text_color(),
            );
        }
    }

    fn rebuild(
        &mut self,
        tree: &Tree,
        root: NodeId,
        rect: egui::Rect,
        style: ChartStyle<'_>,
        dark: bool,
        bg: Color32,
    ) {
        let ChartStyle {
            allocated,
            coloring,
            ..
        } = style;
        let g = Geometry::new(rect);
        let default_text = Color32::from_gray(if dark { 235 } else { 20 });
        let opts = LayoutOptions {
            allocated,
            max_depth: g.rings,
            // About a pixel on the outer edge.
            min_span: 1.0 / (TAU * g.outer().max(1.0)),
            ..Default::default()
        };
        self.arcs = layout(tree, root, &opts);
        self.geometry = g;

        let mut mesh = Mesh::default();
        self.outlines.clear();
        self.labels.clear();
        // Each top-level folder gets its own hue, inherited by the folders below it, so branches
        // stand out. Files keep their extension colours, as in the treemap.
        let mut hues: HashMap<NodeId, f32> = HashMap::new();
        let mut next_hue = 0.0f32;
        for (i, arc) in self.arcs.iter().enumerate() {
            let fill = if let Some(fill) = coloring.fill(tree, arc.id, dark) {
                fill
            } else if arc.is_dir {
                let hue = match tree.parent(arc.id).and_then(|p| hues.get(&p)) {
                    Some(&h) if arc.depth > 1 => h,
                    _ => {
                        // Golden-angle steps keep neighbouring branches far apart in hue.
                        let h = next_hue;
                        next_hue = (next_hue + 0.381_966).fract();
                        h
                    }
                };
                hues.insert(arc.id, hue);
                folder_color(hue, arc.depth, dark)
            } else {
                node_color(tree, arc.id, false, arc.depth, dark)
            };
            let fill = style.dim(arc.id, fill, bg);
            let (inner, outer) = g.radii(arc.depth);
            let n = segments(arc, outer);
            let base = mesh.vertices.len() as u32;
            for s in 0..=n {
                let f = arc.start + arc.span() * s as f32 / n as f32;
                mesh.colored_vertex(g.point(f, inner), fill);
                mesh.colored_vertex(g.point(f, outer), fill);
            }
            for s in 0..n as u32 {
                let v = base + 2 * s;
                mesh.add_triangle(v, v + 1, v + 2);
                mesh.add_triangle(v + 1, v + 3, v + 2);
            }
            // Outlines in the background colour separate neighbours like the gaps in a treemap.
            if arc.span() * TAU * outer >= 3.0 {
                let stroke = Stroke::new(1.0, if arc.is_dir { bg } else { darken(fill, 0.7) });
                self.outlines
                    .push(PathShape::closed_line(g.outline(arc), stroke).into());
            }
            // Cheap pre-filter; the exact fit is checked against the laid-out text when painting.
            let mid_r = (inner + outer) / 2.0;
            if arc.span() * TAU * mid_r >= 30.0 {
                let color = style.text(arc.id, fill, default_text);
                self.labels
                    .push((i, tree.name(arc.id).to_string_lossy().into_owned(), color));
            }
        }
        self.mesh = std::sync::Arc::new(mesh);
    }

    fn hit(&self, p: Pos2) -> Option<Hit> {
        let g = self.geometry;
        let v = p - g.center;
        let dist = v.length();
        if dist < g.hole {
            return Some(Hit::Center);
        }
        if dist >= g.outer() || g.ring <= 0.0 {
            return None;
        }
        let depth = ((dist - g.hole) / g.ring) as u32 + 1;
        let fraction = ((v.y.atan2(v.x) + FRAC_PI_2) / TAU).rem_euclid(1.0);
        self.arcs
            .iter()
            .find(|a| a.depth == depth && a.contains(fraction))
            .copied()
            .map(Hit::Arc)
    }
}

/// Folders fade towards the background the deeper they are.
fn folder_color(hue: f32, depth: u32, dark: bool) -> Color32 {
    let d = depth.min(8) as f32;
    let (s, v) = if dark {
        (0.5 - 0.04 * d, 0.62 - 0.03 * d)
    } else {
        (0.45 - 0.04 * d, 0.8 + 0.015 * d)
    };
    Hsva::new(hue, s, v, 1.0).into()
}

/// Shortens `s` to at most `max` characters, ending with an ellipsis if cut.
fn elide(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}
