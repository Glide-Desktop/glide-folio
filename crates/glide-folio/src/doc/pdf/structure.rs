use std::collections::{HashMap, HashSet};

use hayro::kurbo::{Affine, Point};
use lopdf::{Document, Object, ObjectId};

use super::fields::{Scan, collect_field};
use super::{SIGNATURE_STAMP, annotation_ids, date, decode, note_id};
use crate::doc::{FieldKind, FontInfo, Heading, Hue, Link, Mark, Note, Opened, Rect, Target};

pub(super) fn map_rect(transform: Affine, rect: [f32; 4]) -> Rect {
    let a = transform * Point::new(f64::from(rect[0]), f64::from(rect[1]));
    let b = transform * Point::new(f64::from(rect[2]), f64::from(rect[3]));
    let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
    let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
    Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32)
}

fn numbers(doc: &Document, object: &Object) -> Vec<f32> {
    let object = match object {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(object),
        other => other,
    };
    object.as_array().map(|items| items.iter().filter_map(|item| item.as_float().ok()).collect()).unwrap_or_default()
}

pub(super) fn rect_of(doc: &Document, dict: &lopdf::Dictionary) -> Option<[f32; 4]> {
    let values = numbers(doc, dict.get(b"Rect").ok()?);
    (values.len() == 4).then(|| [values[0], values[1], values[2], values[3]])
}

pub(crate) fn string(doc: &Document, dict: &lopdf::Dictionary, key: &[u8]) -> String {
    match dict.get(key) {
        Ok(Object::String(bytes, _)) => decode(bytes),
        Ok(Object::Name(name)) => String::from_utf8_lossy(name).into_owned(),
        Ok(Object::Reference(id)) => match doc.get_object(*id) {
            Ok(Object::String(bytes, _)) => decode(bytes),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

pub(crate) fn resolve<'a>(doc: &'a Document, object: &'a Object) -> &'a Object {
    match object {
        Object::Reference(id) => doc.get_object(*id).unwrap_or(object),
        other => other,
    }
}

pub(super) fn structure(
    doc: &Document, content_end: usize, transforms: &[Affine], opened: &mut Opened, links: &mut [Vec<Link>],
) {
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    if let Ok(toc) = doc.get_toc() {
        opened.outline = toc
            .toc
            .into_iter()
            .map(|entry| Heading {
                title: entry.title,
                level: entry.level.saturating_sub(1).min(6) as u8,
                page: entry.page.checked_sub(1),
            })
            .collect();
    }
    read_annotations(doc, &pages, transforms, opened, links);
    read_catalog(doc, &pages, content_end, transforms, opened);
    let stamped = signature_stamps(doc, &pages);
    for field in &mut opened.fields {
        if let FieldKind::Signature { stamped: on, .. } = &mut field.kind {
            *on = stamped.contains(&field.name);
        }
    }
    opened.info.fonts = read_fonts(doc, &pages);
}

fn named_dests(doc: &Document) -> HashMap<&[u8], &Object> {
    let mut found: HashMap<&[u8], &Object> = HashMap::new();
    let Ok(catalog) = doc.catalog() else {
        return found;
    };
    if let Ok(dests) = catalog.get(b"Dests").map(|d| resolve(doc, d)).and_then(Object::as_dict) {
        found.extend(dests.iter().map(|(name, dest)| (name.as_slice(), dest)));
    }
    let names = catalog.get(b"Names").map(|n| resolve(doc, n)).and_then(Object::as_dict);
    let mut stack: Vec<&Object> = names.and_then(|n| n.get(b"Dests")).into_iter().collect();
    let mut seen = HashSet::new();
    while let Some(node) = stack.pop() {
        if let Object::Reference(id) = node
            && !seen.insert(*id)
        {
            continue;
        }
        let Ok(node) = resolve(doc, node).as_dict() else {
            continue;
        };
        if let Ok(names) = node.get(b"Names").map(|n| resolve(doc, n)).and_then(Object::as_array) {
            for pair in names.chunks_exact(2) {
                if let Object::String(name, _) = resolve(doc, &pair[0]) {
                    found.entry(name).or_insert(&pair[1]);
                }
            }
        }
        if let Ok(kids) = node.get(b"Kids").map(|k| resolve(doc, k)).and_then(Object::as_array) {
            stack.extend(kids);
        }
    }
    found
}

fn read_annotations(
    doc: &Document, pages: &[ObjectId], transforms: &[Affine], opened: &mut Opened, links: &mut [Vec<Link>],
) {
    let page_of = |id: ObjectId| pages.iter().position(|page| *page == id);
    let named = named_dests(doc);
    for (index, page) in pages.iter().enumerate() {
        let Some(transform) = transforms.get(index).copied() else {
            continue;
        };
        for id in annotation_ids(doc, *page) {
            let Ok(dict) = doc.get_dictionary(id) else {
                continue;
            };
            let Some(subtype) = dict.get(b"Subtype").ok().and_then(|s| s.as_name().ok()) else {
                continue;
            };
            let Some(rect) = rect_of(doc, dict) else {
                continue;
            };
            let area = map_rect(transform, rect);
            if subtype == b"Link" {
                if let Some(target) = link_target(doc, dict, &named, &page_of)
                    && let Some(list) = links.get_mut(index)
                {
                    list.push(Link { rect: area, target });
                }
                continue;
            }
            let mark = match subtype {
                b"Highlight" => Mark::Highlight,
                b"Underline" | b"Squiggly" => Mark::Underline,
                b"StrikeOut" => Mark::Strike,
                b"Text" => Mark::Comment,
                b"Ink" => Mark::Ink,
                b"FreeText" => Mark::Text,
                _ => continue,
            };
            let quads = dict.get(b"QuadPoints").map(|q| numbers(doc, q)).unwrap_or_default();
            let rects: Vec<Rect> = if quads.len() >= 8 {
                quads
                    .chunks_exact(8)
                    .map(|q| {
                        let xs = [q[0], q[2], q[4], q[6]];
                        let ys = [q[1], q[3], q[5], q[7]];
                        let fold = |v: [f32; 4], f: fn(f32, f32) -> f32, s: f32| v.into_iter().fold(s, f);
                        map_rect(
                            transform,
                            [
                                fold(xs, f32::min, f32::MAX),
                                fold(ys, f32::min, f32::MAX),
                                fold(xs, f32::max, f32::MIN),
                                fold(ys, f32::max, f32::MIN),
                            ],
                        )
                    })
                    .collect()
            } else {
                vec![area]
            };
            let color = dict.get(b"C").map(|c| numbers(doc, c)).unwrap_or_default();
            let hue = if color.len() == 3 { Hue::nearest([color[0], color[1], color[2]]) } else { Hue::Yellow };
            let strokes: Vec<Vec<(f32, f32)>> = dict
                .get(b"InkList")
                .ok()
                .and_then(|list| resolve(doc, list).as_array().ok())
                .map(|list| {
                    list.iter()
                        .map(|stroke| {
                            numbers(doc, stroke)
                                .chunks_exact(2)
                                .map(|p| {
                                    let point = transform * Point::new(f64::from(p[0]), f64::from(p[1]));
                                    (point.x as f32, point.y as f32)
                                })
                                .collect::<Vec<_>>()
                        })
                        .filter(|stroke| !stroke.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            opened.notes.push(Note {
                id: note_id(id),
                page: index,
                mark,
                hue,
                rects,
                quote: string(doc, dict, b"Subj"),
                comment: string(doc, dict, b"Contents"),
                author: string(doc, dict, b"T"),
                modified: date(&string(doc, dict, b"M")),
                strokes,
            });
        }
    }
}

fn read_catalog(doc: &Document, pages: &[ObjectId], content_end: usize, transforms: &[Affine], opened: &mut Opened) {
    let page_of = |id: ObjectId| pages.iter().position(|page| *page == id);
    let catalog = doc.catalog().ok();
    if let Some(catalog) = catalog {
        if let Some(form) = catalog.get(b"AcroForm").ok().map(|f| resolve(doc, f)).and_then(|f| f.as_dict().ok())
            && let Some(fields) = form.get(b"Fields").ok().map(|f| resolve(doc, f)).and_then(|f| f.as_array().ok())
        {
            let widget_pages: HashMap<ObjectId, usize> = pages
                .iter()
                .enumerate()
                .flat_map(|(index, page)| annotation_ids(doc, *page).into_iter().map(move |id| (id, index)))
                .collect();
            let scan = Scan { doc, page_of: &page_of, widget_pages: &widget_pages, transforms, content_end };
            for field in fields {
                if let Ok(id) = field.as_reference() {
                    collect_field(&scan, id, "", None, &mut opened.fields, 0);
                }
            }
        }
        let names = catalog.get(b"Names").ok().map(|n| resolve(doc, n)).and_then(|n| n.as_dict().ok());
        opened.info.javascript = names.is_some_and(|n| n.has(b"JavaScript"))
            || catalog
                .get(b"OpenAction")
                .ok()
                .map(|a| resolve(doc, a))
                .and_then(|a| a.as_dict().ok())
                .is_some_and(|a| a.get(b"S").ok().and_then(|s| s.as_name().ok()) == Some(b"JavaScript"));
        opened.info.attachments = names
            .and_then(|n| n.get(b"EmbeddedFiles").ok())
            .map(|e| resolve(doc, e))
            .and_then(|e| e.as_dict().ok())
            .and_then(|e| e.get(b"Names").ok())
            .map(|n| resolve(doc, n))
            .and_then(|n| n.as_array().ok())
            .map_or(0, |n| n.len() / 2);
    }
    if let Ok(encrypt) = doc.trailer.get(b"Encrypt").map(|e| resolve(doc, e))
        && let Ok(encrypt) = encrypt.as_dict()
        && let Ok(bits) = encrypt.get(b"P").and_then(Object::as_i64)
    {
        opened.info.print = bits & 4 != 0;
        opened.info.copy = bits & 16 != 0;
    }
}

fn read_fonts(doc: &Document, pages: &[ObjectId]) -> Vec<FontInfo> {
    let mut fonts: Vec<FontInfo> = Vec::new();
    for page in pages.iter().take(60) {
        let Ok(found) = doc.get_page_fonts(*page) else {
            continue;
        };
        for font in found.values() {
            let name = font.get(b"BaseFont").ok().and_then(|n| n.as_name().ok()).map(|n| {
                let name = String::from_utf8_lossy(n).into_owned();
                name.split_once('+').map_or(name.clone(), |(_, rest)| rest.to_string())
            });
            let Some(name) = name else {
                continue;
            };
            if fonts.iter().any(|f| f.name == name) {
                continue;
            }
            let kind = font
                .get(b"Subtype")
                .ok()
                .and_then(|n| n.as_name().ok())
                .map(|n| String::from_utf8_lossy(n).into_owned())
                .unwrap_or_default();
            let descriptor =
                font.get(b"FontDescriptor").ok().map(|d| resolve(doc, d)).and_then(|d| d.as_dict().ok()).or_else(
                    || {
                        font.get(b"DescendantFonts")
                            .ok()
                            .map(|d| resolve(doc, d))
                            .and_then(|d| d.as_array().ok())
                            .and_then(|d| d.first())
                            .map(|d| resolve(doc, d))
                            .and_then(|d| d.as_dict().ok())
                            .and_then(|d| d.get(b"FontDescriptor").ok())
                            .map(|d| resolve(doc, d))
                            .and_then(|d| d.as_dict().ok())
                    },
                );
            let embedded = descriptor.is_some_and(|d| d.has(b"FontFile") || d.has(b"FontFile2") || d.has(b"FontFile3"));
            fonts.push(FontInfo { name, embedded, kind });
        }
    }
    fonts
}

fn signature_stamps(doc: &Document, pages: &[ObjectId]) -> Vec<String> {
    pages
        .iter()
        .flat_map(|page| annotation_ids(doc, *page))
        .filter_map(|id| {
            let dict = doc.get_dictionary(id).ok()?;
            let stamp = dict.get(b"Subtype").ok().and_then(|s| s.as_name().ok()) == Some(b"Stamp");
            stamp.then(|| string(doc, dict, b"NM").strip_prefix(SIGNATURE_STAMP).map(str::to_string)).flatten()
        })
        .collect()
}

fn link_target(
    doc: &Document, dict: &lopdf::Dictionary, named: &HashMap<&[u8], &Object>,
    page_of: &dyn Fn(ObjectId) -> Option<usize>,
) -> Option<Target> {
    let dest_page = |dest: &Object| -> Option<Target> {
        let dest = match resolve(doc, dest) {
            Object::String(name, _) | Object::Name(name) => resolve(doc, named.get(name.as_slice())?),
            other => other,
        };
        let array = match dest {
            Object::Array(items) => items.clone(),
            Object::Dictionary(d) => {
                d.get(b"D").ok().map(|d| resolve(doc, d)).and_then(|d| d.as_array().ok()).cloned()?
            }
            _ => return None,
        };
        let first = array.first()?;
        match first {
            Object::Reference(id) => page_of(*id).map(Target::Page),
            Object::Integer(n) => usize::try_from(*n).ok().map(Target::Page),
            _ => None,
        }
    };
    if let Ok(action) = dict.get(b"A").map(|a| resolve(doc, a)).and_then(Object::as_dict) {
        let kind = action.get(b"S").ok().and_then(|s| s.as_name().ok());
        return match kind {
            Some(b"URI") => {
                let uri = string(doc, action, b"URI");
                (!uri.is_empty()).then_some(Target::Uri(uri))
            }
            Some(b"GoTo") => action.get(b"D").ok().and_then(dest_page),
            _ => None,
        };
    }
    dict.get(b"Dest").ok().and_then(dest_page)
}
