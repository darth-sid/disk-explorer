use std::f32::consts::{PI, TAU};

use egui::text::{LayoutJob, TextWrapping};
use egui::{Color32, FontId, Painter, Pos2, Rect, Sense, Stroke, vec2};

use super::app::{Nav, display_name, human_size, tile_color};
use crate::tree::{Kind, NodeId, Tree};

/// Entries shown around the centre; the rest are merged into one body.
const MAX_CHILDREN: usize = 24;
/// Entries shown around each child.
const MAX_GRANDCHILDREN: usize = 10;
/// Smallest drawn radius, so tiny entries stay visible as dots.
pub const MIN_RADIUS: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Node(NodeId),
    /// Siblings too small to show individually, merged.
    Rest { count: usize },
}

pub struct Body {
    pub item: Item,
    pub size: u64,
    pub center: Pos2,
    pub radius: f32,
    /// Index of the body this one hangs off; `None` for the centre.
    pub parent: Option<usize>,
    /// 0 for the centre, 1 for its children, 2 for grandchildren.
    pub depth: u8,
    /// Position among siblings, largest first.
    pub slot: usize,
}

pub struct Orbits {
    pub center: Pos2,
    /// Radii of the rings children and grandchildren sit on.
    pub rings: [f32; 2],
    /// Parents always precede their children.
    pub bodies: Vec<Body>,
}

/// Lays out `dir` as a centre body with its children on one ring and their
/// children fanned out on a second. Every body's area is proportional to its
/// size on one shared scale, the largest at which nothing overlaps.
pub fn layout(tree: &Tree, dir: NodeId, bounds: Rect) -> Orbits {
    let center = bounds.center();
    let outer = (bounds.width().min(bounds.height()) / 2.0 - 8.0).max(1.0);
    let rings = [outer * 0.45, outer * 0.8];

    let mut slots = vec![Slot { item: Item::Node(dir), size: tree.node(dir).size, angle: 0.0, span: TAU, parent: None, depth: 0, slot: 0 }];
    for (index, (item, size, start, span)) in fan(tree, dir, MAX_CHILDREN, -PI / 2.0, TAU).into_iter().enumerate() {
        slots.push(Slot { item, size, angle: start + span / 2.0, span, parent: Some(0), depth: 1, slot: index });
        if let Item::Node(child) = item {
            if tree.node(child).kind == Kind::Dir {
                let parent = slots.len() - 1;
                for (index, (item, size, start, span)) in fan(tree, child, MAX_GRANDCHILDREN, start, span).into_iter().enumerate() {
                    slots.push(Slot { item, size, angle: start + span / 2.0, span, parent: Some(parent), depth: 2, slot: index });
                }
            }
        }
    }

    let scale = shared_scale(&slots, tree.node(dir).size, outer, rings);
    let total = tree.node(dir).size.max(1) as f32;
    let bodies = slots
        .iter()
        .map(|s| {
            let distance = match s.depth {
                0 => 0.0,
                d => rings[d as usize - 1],
            };
            Body {
                item: s.item,
                size: s.size,
                center: center + distance * vec2(s.angle.cos(), s.angle.sin()),
                radius: (scale * (s.size as f32 / total).sqrt()).max(MIN_RADIUS),
                parent: s.parent,
                depth: s.depth,
                slot: s.slot,
            }
        })
        .collect();
    Orbits { center, rings, bodies }
}

/// Draws `dir` as a centre body ringed by its children and grandchildren.
/// Clicking a directory opens it (an outer one opens both levels) and
/// double-clicking a file reveals it; clicking the centre or right-clicking
/// goes up. Also returns the child under the
/// pointer, or the child an outer body hangs off, for linking with the list.
///
/// `arrival` runs from 0 to 1 just after `dir` is first shown; bodies drift
/// out from the centre and fade in as it does.
pub fn view(
    ui: &mut egui::Ui,
    tree: &Tree,
    dir: NodeId,
    highlight: Option<NodeId>,
    arrival: f32,
) -> (Option<Nav>, Option<NodeId>) {
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click());
    let mut orbits = layout(tree, dir, response.rect.shrink(4.0));
    let eased = 1.0 - (1.0 - arrival).powi(3);
    if arrival < 1.0 {
        emerge(&mut orbits, eased);
        ui.ctx().request_repaint();
    }
    let bodies = &orbits.bodies;
    let visuals = ui.visuals();

    let ring_stroke = Stroke::new(1.0, visuals.weak_text_color().gamma_multiply(0.12 * eased));
    for ring in orbits.rings {
        painter.circle_stroke(orbits.center, ring, ring_stroke);
    }

    let mut colors: Vec<Color32> = Vec::with_capacity(bodies.len());
    for body in bodies {
        let color = match (body.item, body.depth) {
            (_, 0) => visuals.widgets.inactive.bg_fill,
            (Item::Rest { .. }, _) => Color32::from_gray(85),
            (Item::Node(id), 1) => tile_color(body.slot, tree.node(id).kind),
            (Item::Node(id), _) => {
                let fade = if tree.node(id).kind == Kind::Dir { 0.25 } else { 0.45 };
                colors[body.parent.unwrap()].lerp_to_gamma(visuals.panel_fill, fade)
            }
        };
        colors.push(color);
    }
    let colors: Vec<Color32> = bodies
        .iter()
        .zip(colors)
        .map(|(body, color)| if body.depth == 0 { color } else { color.gamma_multiply(eased) })
        .collect();

    for (body, &color) in bodies.iter().zip(&colors).skip(1) {
        let from = bodies[body.parent.unwrap()].center;
        painter.line_segment([from, body.center], Stroke::new(1.2, color.gamma_multiply(0.55)));
    }

    // The smallest body under the pointer wins, so small ones stay reachable.
    let hit = response.hover_pos().and_then(|p| {
        (0..bodies.len())
            .filter(|&i| bodies[i].center.distance(p) <= bodies[i].radius.max(4.0))
            .min_by(|&a, &b| bodies[a].radius.total_cmp(&bodies[b].radius))
    });
    // The first-ring body that `i` is, or hangs off.
    let child_of = |i: usize| match bodies[i].depth {
        2 => bodies[i].parent,
        1 => Some(i),
        _ => None,
    };
    let linked = hit.and_then(child_of).and_then(|i| match bodies[i].item {
        Item::Node(id) => Some(id),
        Item::Rest { .. } => None,
    });

    for (i, (body, &color)) in bodies.iter().zip(&colors).enumerate() {
        let lit = hit == Some(i)
            || (body.depth == 1 && matches!(body.item, Item::Node(id) if highlight == Some(id)));
        if lit {
            let fill = color.lerp_to_gamma(Color32::WHITE, 0.3);
            painter.circle(body.center, body.radius, fill, Stroke::new(1.5, Color32::WHITE));
        } else {
            painter.circle_filled(body.center, body.radius, color);
        }
        if body.depth == 0 || arrival > 0.7 {
            draw_label(&painter, tree, body);
        }
    }

    let (clicked, double_clicked, up) = (response.clicked(), response.double_clicked(), response.secondary_clicked());
    if let Some(i) = hit {
        response.on_hover_text_at_pointer(tooltip(tree, dir, &bodies[i]));
    }

    let opens = |i: usize| match bodies[i].item {
        Item::Node(id) if tree.node(id).kind == Kind::Dir => Some(id),
        _ => None,
    };
    let reveals = |i: usize| match bodies[i].item {
        Item::Node(id) if tree.node(id).kind != Kind::Dir => Some(id),
        _ => None,
    };
    // A double-click's second click also counts as a click, so it's handled
    // first and never navigates.
    let nav = match hit {
        _ if up => Some(Nav::Up),
        Some(i) if double_clicked => match (bodies[i].depth, reveals(i)) {
            (1, Some(id)) => Some(Nav::Reveal(vec![id])),
            (2, Some(id)) => opens(bodies[i].parent.unwrap()).map(|parent| Nav::Reveal(vec![parent, id])),
            _ => None,
        },
        Some(0) if clicked => Some(Nav::Up),
        Some(i) if clicked => match (bodies[i].depth, opens(i)) {
            (1, Some(id)) => Some(Nav::Open(vec![id])),
            (2, Some(id)) => opens(bodies[i].parent.unwrap()).map(|parent| Nav::Open(vec![parent, id])),
            _ => None,
        },
        _ => None,
    };
    (nav, linked)
}

/// Pulls everything toward the centre and shrinks it, by `1 - eased`.
fn emerge(orbits: &mut Orbits, eased: f32) {
    let spread = 0.35 + 0.65 * eased;
    for ring in &mut orbits.rings {
        *ring *= spread;
    }
    for body in orbits.bodies.iter_mut().filter(|b| b.depth > 0) {
        body.center = orbits.center + (body.center - orbits.center) * spread;
        body.radius *= 0.5 + 0.5 * eased;
    }
}

fn tooltip(tree: &Tree, dir: NodeId, body: &Body) -> String {
    let share = 100.0 * body.size as f64 / tree.node(dir).size.max(1) as f64;
    let name = match body.item {
        Item::Node(id) => tree.name(id).to_owned(),
        Item::Rest { count } => format!("{count} smaller items"),
    };
    format!("{name}\n{}  ·  {share:.1}%", human_size(body.size))
}

fn draw_label(painter: &Painter, tree: &Tree, body: &Body) {
    let Item::Node(id) = body.item else {
        return;
    };
    let min_radius = if body.depth == 0 { 0.0 } else { 16.0 };
    if body.radius < min_radius {
        return;
    }
    let width = body.radius * 1.6;
    let name_size = if body.depth == 0 { 15.0 } else { 12.0 };
    let name = fitted(painter, display_name(tree, id), name_size, width);
    let show_size = body.depth == 0 || body.radius >= 26.0;
    let offset = if show_size { -7.0 } else { 0.0 };
    painter.galley(body.center + vec2(-name.size().x / 2.0, offset - name.size().y / 2.0), name, Color32::WHITE);
    if show_size {
        let size = fitted(painter, human_size(body.size), name_size - 2.0, width);
        let pos = body.center + vec2(-size.size().x / 2.0, 9.0 - size.size().y / 2.0);
        painter.galley(pos, size, Color32::WHITE);
    }
}

/// Lays out one line of text, cut short with an ellipsis past `max_width`.
fn fitted(painter: &Painter, text: String, size: f32, max_width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text, FontId::proportional(size), Color32::from_white_alpha(235));
    job.wrap = TextWrapping { max_width, max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    painter.layout_job(job)
}

struct Slot {
    item: Item,
    size: u64,
    /// Direction from the centre, radians.
    angle: f32,
    /// Angular room this body owns.
    span: f32,
    parent: Option<usize>,
    depth: u8,
    slot: usize,
}

/// Splits the arc `[start, start + span)` among `dir`'s largest children,
/// each getting room in proportion to its radius so circles fit evenly.
/// Returns (item, size, arc start, arc span).
fn fan(tree: &Tree, dir: NodeId, max: usize, start: f32, span: f32) -> Vec<(Item, u64, f32, f32)> {
    let children = tree.children(dir);
    let mut items: Vec<(Item, u64)> = Vec::new();
    if children.len() > max {
        let shown = &children[..max - 1];
        items.extend(shown.iter().map(|&c| (Item::Node(c), tree.node(c).size)));
        let rest = &children[max - 1..];
        let rest_size = rest.iter().map(|&c| tree.node(c).size).sum();
        items.push((Item::Rest { count: rest.len() }, rest_size));
    } else {
        items.extend(children.iter().map(|&c| (Item::Node(c), tree.node(c).size)));
    }

    let weight = |size: u64| (size as f32).sqrt();
    let total: f32 = items.iter().map(|&(_, s)| weight(s)).sum();
    let mut angle = start;
    items
        .into_iter()
        .map(|(item, size)| {
            let own = if total > 0.0 { span * weight(size) / total } else { 0.0 };
            let arc = (item, size, angle, own);
            angle += own;
            arc
        })
        .collect()
}

/// The radius a body holding everything would get: the largest value for
/// which every body fits inside its wedge, rings don't collide and nothing
/// leaves the bounds.
fn shared_scale(slots: &[Slot], total: u64, outer: f32, rings: [f32; 2]) -> f32 {
    const PADDING: f32 = 0.92;
    let total = total.max(1) as f32;
    let unit = |size: u64| (size as f32 / total).sqrt().max(f32::EPSILON);
    // Distance from a wedge's centre line to its edge, at radius `ring`.
    let wedge = |ring: f32, span: f32| ring * (span.min(PI) / 2.0).sin() * PADDING;

    let mut scale = outer * 0.9;
    for s in slots {
        let r = unit(s.size);
        match s.depth {
            1 => {
                scale = scale.min(wedge(rings[0], s.span) / r);
                scale = scale.min(rings[0] * PADDING / (1.0 + r));
            }
            2 => {
                let parent = unit(slots[s.parent.unwrap()].size);
                scale = scale.min(wedge(rings[1], s.span) / r);
                scale = scale.min((rings[1] - rings[0]) * PADDING / (parent + r));
                scale = scale.min((outer - rings[1]) / r);
            }
            _ => {}
        }
    }
    scale
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;
    use crate::tree::{Tree, TreeBuilder};
    use egui::pos2;

    /// root with `n` files of decreasing size and one subdirectory of 15 files.
    fn sample(n: u64) -> Tree {
        let b = TreeBuilder::default();
        let mut children = Vec::new();
        let mut total = 0;
        for i in 0..n {
            let size = (n - i) * 1000;
            children.push((size, b.leaf(Kind::File, size, OsStr::new(&format!("f{i}")))));
            total += size;
        }
        let sub: Vec<_> = (0..15).map(|i| (500, b.leaf(Kind::File, 500, OsStr::new(&format!("g{i}"))))).collect();
        children.push((7500, b.dir(7500, sub, OsStr::new("sub"))));
        b.dir(total + 7500, children, OsStr::new("root"));
        b.finish()
    }

    fn bounds() -> Rect {
        Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0))
    }

    #[test]
    fn areas_share_one_scale() {
        let tree = sample(30);
        let orbits = layout(&tree, tree.root().unwrap(), bounds());
        let scaled: Vec<f32> = orbits
            .bodies
            .iter()
            .filter(|b| b.radius > MIN_RADIUS)
            .map(|b| b.radius * b.radius / b.size as f32)
            .collect();
        for ratio in &scaled {
            assert!((ratio / scaled[0] - 1.0).abs() < 1e-3, "area/size ratios differ: {scaled:?}");
        }
    }

    #[test]
    fn bodies_stay_inside_and_never_overlap() {
        let tree = sample(30);
        let orbits = layout(&tree, tree.root().unwrap(), bounds());
        let bodies = &orbits.bodies;
        for (i, a) in bodies.iter().enumerate() {
            assert!(bounds().contains(a.center + vec2(a.radius, a.radius)));
            assert!(bounds().contains(a.center - vec2(a.radius, a.radius)));
            for b in &bodies[i + 1..] {
                if a.radius > MIN_RADIUS && b.radius > MIN_RADIUS {
                    let gap = a.center.distance(b.center) - a.radius - b.radius;
                    assert!(gap > -0.01, "{:?} and {:?} overlap by {}", a.item, b.item, -gap);
                }
            }
        }
    }

    #[test]
    fn merges_children_beyond_the_limit() {
        let tree = sample(30);
        let orbits = layout(&tree, tree.root().unwrap(), bounds());
        let first_ring: Vec<_> = orbits.bodies.iter().filter(|b| b.depth == 1).collect();
        assert_eq!(first_ring.len(), MAX_CHILDREN);
        assert_eq!(first_ring.last().unwrap().item, Item::Rest { count: 31 - (MAX_CHILDREN - 1) });

        let grandchildren = orbits.bodies.iter().filter(|b| b.depth == 2).count();
        assert_eq!(grandchildren, 0, "sub is merged into the rest, so its children aren't shown");
    }

    #[test]
    fn shows_grandchildren_of_visible_directories() {
        let tree = sample(5);
        let orbits = layout(&tree, tree.root().unwrap(), bounds());
        let grandchildren: Vec<_> = orbits.bodies.iter().filter(|b| b.depth == 2).collect();
        assert_eq!(grandchildren.len(), MAX_GRANDCHILDREN);
        assert_eq!(grandchildren.last().unwrap().item, Item::Rest { count: 15 - (MAX_GRANDCHILDREN - 1) });
        assert!(grandchildren.iter().all(|g| orbits.bodies[g.parent.unwrap()].depth == 1));
    }
}
