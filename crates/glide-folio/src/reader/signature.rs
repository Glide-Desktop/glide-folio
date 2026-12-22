use crate::doc::{Rect, Size};

pub const FREE_SIGNATURE_WIDTH: f32 = 160.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Stamp {
    pub field: Option<usize>,
    pub page: usize,
    pub rect: Rect,
    pub strokes: Vec<Vec<(f32, f32)>>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Signing {
    pub field: Option<usize>,
    pub strokes: Vec<Vec<(f32, f32)>>,
}

fn bounds(strokes: &[Vec<(f32, f32)>]) -> Option<(f32, f32, f32, f32)> {
    let mut points = strokes.iter().flatten();
    let &(x, y) = points.next()?;
    Some(points.fold((x, y, x, y), |(x0, y0, x1, y1), &(x, y)| (x0.min(x), y0.min(y), x1.max(x), y1.max(y))))
}

#[must_use]
pub fn fit_strokes(strokes: &[Vec<(f32, f32)>], target: Rect) -> Vec<Vec<(f32, f32)>> {
    let Some((x0, y0, x1, y1)) = bounds(strokes) else {
        return Vec::new();
    };
    let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
    let scale = (target.w * 0.9 / w).min(target.h * 0.9 / h);
    let left = target.x + (target.w - (x1 - x0) * scale) / 2.0;
    let top = target.y + (target.h - (y1 - y0) * scale) / 2.0;
    strokes
        .iter()
        .map(|stroke| stroke.iter().map(|(x, y)| (left + (x - x0) * scale, top + (y - y0) * scale)).collect())
        .collect()
}

#[must_use]
pub fn free_rect(strokes: &[Vec<(f32, f32)>], page: Size, x: f32, y: f32) -> Rect {
    let aspect = bounds(strokes).map_or(0.35, |(x0, y0, x1, y1)| (y1 - y0).max(1.0) / (x1 - x0).max(1.0));
    let w = FREE_SIGNATURE_WIDTH.min(page.w * 0.8);
    let h = (w * aspect).clamp(24.0, 96.0).min(page.h * 0.8);
    let left = (x - w / 2.0).clamp(0.0, (page.w - w).max(0.0));
    let top = (y - h / 2.0).clamp(0.0, (page.h - h).max(0.0));
    Rect::new(left, top, w, h)
}
