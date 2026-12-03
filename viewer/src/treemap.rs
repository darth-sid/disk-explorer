use egui::{Rect, pos2};

/// Squarified treemap layout (Bruls, Huizing & van Wijk): each rect's area is
/// proportional to its size, with aspect ratios kept close to 1 so small
/// entries stay visible. `sizes` must be sorted largest first.
pub fn squarify(sizes: &[u64], bounds: Rect) -> Vec<Rect> {
    let total: f64 = sizes.iter().map(|&s| s as f64).sum();
    if total <= 0.0 || bounds.area() <= 0.0 {
        return vec![Rect::NOTHING; sizes.len()];
    }
    let scale = bounds.area() as f64 / total;
    let areas: Vec<f64> = sizes.iter().map(|&s| s as f64 * scale).collect();

    let mut rects = Vec::with_capacity(sizes.len());
    let mut free = bounds;
    let mut start = 0;
    while start < areas.len() {
        let side = free.width().min(free.height()) as f64;
        let mut end = start + 1;
        while end < areas.len() && worst(&areas[start..=end], side) <= worst(&areas[start..end], side) {
            end += 1;
        }
        free = lay_row(&areas[start..end], free, &mut rects);
        start = end;
    }
    rects
}

/// The worst aspect ratio in `row` if laid along a side of length `side`.
fn worst(row: &[f64], side: f64) -> f64 {
    let sum: f64 = row.iter().sum();
    let (largest, smallest) = (row[0], row[row.len() - 1]);
    let (side2, sum2) = (side * side, sum * sum);
    f64::max(side2 * largest / sum2, sum2 / (side2 * smallest))
}

/// Places `row` as a strip along the shorter side of `free`; returns what's left.
fn lay_row(row: &[f64], free: Rect, out: &mut Vec<Rect>) -> Rect {
    let sum: f64 = row.iter().sum();
    let (left, top, right, bottom) =
        (free.left() as f64, free.top() as f64, free.right() as f64, free.bottom() as f64);

    if free.width() >= free.height() {
        let strip = sum / (bottom - top).max(f64::EPSILON);
        let mut y = top;
        for (i, &area) in row.iter().enumerate() {
            let next = if i + 1 == row.len() { bottom } else { y + area / strip };
            out.push(Rect::from_min_max(pos2(left as f32, y as f32), pos2((left + strip) as f32, next as f32)));
            y = next;
        }
        Rect::from_min_max(pos2((left + strip) as f32, top as f32), free.max)
    } else {
        let strip = sum / (right - left).max(f64::EPSILON);
        let mut x = left;
        for (i, &area) in row.iter().enumerate() {
            let next = if i + 1 == row.len() { right } else { x + area / strip };
            out.push(Rect::from_min_max(pos2(x as f32, top as f32), pos2(next as f32, (top + strip) as f32)));
            x = next;
        }
        Rect::from_min_max(pos2(left as f32, (top + strip) as f32), free.max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_are_proportional_and_tile_the_bounds() {
        let bounds = Rect::from_min_max(pos2(0.0, 0.0), pos2(600.0, 400.0));
        let sizes = [600, 600, 400, 400, 300, 200, 200, 100, 50, 25, 25];
        let rects = squarify(&sizes, bounds);

        let total: u64 = sizes.iter().sum();
        for (&size, rect) in sizes.iter().zip(&rects) {
            let expected = bounds.area() * size as f32 / total as f32;
            assert!((rect.area() - expected).abs() < 0.5, "{rect:?} should have area {expected}");
            assert!(bounds.expand(0.01).contains_rect(*rect), "{rect:?} escapes bounds");
        }
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(a.intersect(*b).area() < 0.01, "{a:?} overlaps {b:?}");
            }
        }
    }

    #[test]
    fn handles_empty_input() {
        let bounds = Rect::from_min_max(pos2(0.0, 0.0), pos2(10.0, 10.0));
        assert!(squarify(&[], bounds).is_empty());
    }
}
