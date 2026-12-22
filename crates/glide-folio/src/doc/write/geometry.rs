use lopdf::{Document, Object, ObjectId};

use crate::doc::Rect;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub x0: f32,
    pub y0: f32,
    pub w: f32,
    pub h: f32,
    pub rotate: i64,
}

impl Geometry {
    #[must_use]
    pub fn to_pdf(&self, u: f32, v: f32) -> (f32, f32) {
        let (u, v) = match self.rotate.rem_euclid(360) {
            90 => (v, self.h - u),
            180 => (self.w - u, self.h - v),
            270 => (self.w - v, u),
            _ => (u, v),
        };
        (self.x0 + u, self.y0 + self.h - v)
    }

    #[must_use]
    pub fn rect(&self, rect: &Rect) -> [f32; 4] {
        let a = self.to_pdf(rect.x, rect.y);
        let b = self.to_pdf(rect.right(), rect.bottom());
        [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
    }
}

pub(super) fn inherited<'a>(doc: &'a Document, page: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut current = doc.get_dictionary(page).ok()?;
    for _ in 0..32 {
        if let Ok(value) = current.get(key) {
            return Some(value);
        }
        let parent = current.get(b"Parent").ok()?.as_reference().ok()?;
        current = doc.get_dictionary(parent).ok()?;
    }
    None
}

fn boxed(doc: &Document, object: Option<&Object>) -> Option<[f32; 4]> {
    let object = match object? {
        Object::Reference(id) => doc.get_object(*id).ok()?,
        other => other,
    };
    let values: Vec<f32> = object.as_array().ok()?.iter().filter_map(|v| v.as_float().ok()).collect();
    (values.len() == 4).then(|| {
        [values[0].min(values[2]), values[1].min(values[3]), values[0].max(values[2]), values[1].max(values[3])]
    })
}

#[must_use]
pub fn geometry(doc: &Document, page: ObjectId) -> Geometry {
    let media = boxed(doc, inherited(doc, page, b"MediaBox")).unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let crop = boxed(doc, inherited(doc, page, b"CropBox"))
        .map_or(media, |c| [c[0].max(media[0]), c[1].max(media[1]), c[2].min(media[2]), c[3].min(media[3])]);
    let rotate = inherited(doc, page, b"Rotate").and_then(|r| r.as_i64().ok()).unwrap_or(0);
    Geometry { x0: crop[0], y0: crop[1], w: crop[2] - crop[0], h: crop[3] - crop[1], rotate }
}
