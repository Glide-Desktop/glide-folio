use std::path::Path;

use lopdf::{Dictionary, Document, Object, ObjectId, dictionary};

use super::geometry::{Geometry, geometry};
use super::{WriteError, now, reals, update};
use crate::doc::pdf::{self, encode, note_id};
use crate::doc::{Hue, Mark, Note, Rect};

fn note_bounds(note: &Note) -> Rect {
    note.rects
        .iter()
        .copied()
        .reduce(|a, b| a.union(&b))
        .or_else(|| {
            let xs = note.strokes.iter().flatten().map(|p| p.0);
            let ys = note.strokes.iter().flatten().map(|p| p.1);
            let (x0, x1) = (xs.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max));
            let (y0, y1) = (ys.clone().fold(f32::MAX, f32::min), ys.fold(f32::MIN, f32::max));
            (x0 <= x1).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
        })
        .unwrap_or_default()
}

fn annotation(note: &Note, geometry: &Geometry) -> Dictionary {
    let rgb = note.hue.rgb().map(|c| f32::from(c) / 255.0);
    let subtype = match note.mark {
        Mark::Highlight => "Highlight",
        Mark::Underline => "Underline",
        Mark::Strike => "StrikeOut",
        Mark::Comment => "Text",
        Mark::Ink => "Ink",
        Mark::Text => "FreeText",
    };
    let mut dict = dictionary! {
        "Type" => "Annot",
        "Subtype" => subtype,
        "Rect" => reals(geometry.rect(&note_bounds(note))),
        "C" => reals(rgb),
        "F" => 4,
        "M" => Object::string_literal(now()),
        "NM" => Object::string_literal(format!("folio-{}", note.id)),
    };
    if !note.comment.is_empty() {
        dict.set("Contents", Object::String(encode(&note.comment), lopdf::StringFormat::Literal));
    }
    if !note.author.is_empty() {
        dict.set("T", Object::String(encode(&note.author), lopdf::StringFormat::Literal));
    }
    if !note.quote.is_empty() {
        dict.set("Subj", Object::String(encode(&note.quote), lopdf::StringFormat::Literal));
    }
    match note.mark {
        Mark::Highlight | Mark::Underline | Mark::Strike => {
            let quads: Vec<f32> = note
                .rects
                .iter()
                .flat_map(|rect| {
                    let [x0, y0, x1, y1] = geometry.rect(rect);
                    [x0, y1, x1, y1, x0, y0, x1, y0]
                })
                .collect();
            dict.set("QuadPoints", reals(quads));
            if note.mark == Mark::Highlight {
                dict.set("CA", Object::Real(0.45));
            }
        }
        Mark::Comment => {
            dict.set("Name", Object::Name(b"Comment".to_vec()));
            dict.set("Open", Object::Boolean(false));
        }
        Mark::Ink => {
            let strokes: Vec<Object> = note
                .strokes
                .iter()
                .map(|stroke| {
                    reals(stroke.iter().flat_map(|(u, v)| {
                        let (x, y) = geometry.to_pdf(*u, *v);
                        [x, y]
                    }))
                })
                .collect();
            dict.set("InkList", Object::Array(strokes));
            dict.set("BS", dictionary! { "W" => 2 });
        }
        Mark::Text => {
            dict.set("DA", Object::string_literal("/Helv 12 Tf 0 g"));
        }
    }
    dict
}

pub fn save_notes(path: &Path, target: &Path, notes: &[Note]) -> Result<(), WriteError> {
    update(path, target, |doc| {
        write_notes(doc, notes);
        Ok(())
    })
}

pub(super) fn write_notes(doc: &mut Document, notes: &[Note]) {
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    for (index, page) in pages.iter().enumerate() {
        let geometry = geometry(doc, *page);
        let (holder, raw) = annotations_of(doc, *page);
        let existing: Vec<ObjectId> = raw.iter().filter_map(|item| item.as_reference().ok()).collect();
        let mut keep: Vec<Object> = raw.iter().filter(|item| item.as_reference().is_err()).cloned().collect();
        for id in &existing {
            let managed = doc
                .get_dictionary(*id)
                .ok()
                .and_then(|d| d.get(b"Subtype").ok())
                .and_then(|s| s.as_name().ok())
                .is_some_and(|name| pdf::MANAGED.contains(&name) && name != b"Popup");
            if !managed {
                keep.push(Object::Reference(*id));
                continue;
            }
            if let Some(note) = notes.iter().find(|n| n.id == note_id(*id) && n.page == index) {
                if let Ok(dict) = doc.get_dictionary_mut(*id) {
                    refresh_annotation(dict, note);
                }
                keep.push(Object::Reference(*id));
            }
        }
        let existing_ids: Vec<u64> = existing.iter().map(|id| note_id(*id)).collect();
        for note in notes.iter().filter(|n| n.page == index && !existing_ids.contains(&n.id)) {
            let mut dict = annotation(note, &geometry);
            dict.set("P", Object::Reference(*page));
            let id = doc.add_object(dict);
            keep.push(Object::Reference(id));
        }
        let unchanged = keep.len() == raw.len() && keep.iter().all(|item| raw.contains(item));
        if unchanged {
            continue;
        }
        match holder {
            Some(array) => {
                doc.objects.insert(array, Object::Array(keep));
            }
            None => {
                if let Ok(dict) = doc.get_dictionary_mut(*page) {
                    if keep.is_empty() {
                        dict.remove(b"Annots");
                    } else {
                        dict.set("Annots", Object::Array(keep));
                    }
                }
            }
        }
    }
}

fn refresh_annotation(dict: &mut Dictionary, note: &Note) {
    let rgb = reals(note.hue.rgb().map(|c| f32::from(c) / 255.0));
    let contents = Object::String(encode(&note.comment), lopdf::StringFormat::Literal);
    let same_colour = match dict.get(b"C").and_then(Object::as_array) {
        Ok(c) => {
            let c: Vec<f32> = c.iter().filter_map(|v| v.as_float().ok()).collect();
            c.len() == 3 && Hue::nearest([c[0], c[1], c[2]]) == note.hue
        }
        Err(_) => note.hue == Hue::Yellow,
    };
    let same_text = match dict.get(b"Contents") {
        Ok(Object::String(bytes, _)) => pdf::decode(bytes) == note.comment,
        _ => note.comment.is_empty(),
    };
    if !same_colour || !same_text {
        dict.set("C", rgb);
        dict.set("Contents", contents);
        dict.set("M", Object::string_literal(now()));
    }
}

pub(super) fn annotations_of(doc: &Document, page: ObjectId) -> (Option<ObjectId>, Vec<Object>) {
    let Ok(dict) = doc.get_dictionary(page) else {
        return (None, Vec::new());
    };
    match dict.get(b"Annots") {
        Ok(Object::Reference(id)) => match doc.get_object(*id) {
            Ok(Object::Array(items)) => (Some(*id), items.clone()),
            _ => (None, Vec::new()),
        },
        Ok(Object::Array(items)) => (None, items.clone()),
        _ => (None, Vec::new()),
    }
}
