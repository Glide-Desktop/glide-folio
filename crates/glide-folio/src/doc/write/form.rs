use std::fmt::Write;
use std::path::Path;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use super::geometry::{geometry, inherited};
use super::notes::{annotations_of, write_notes};
use super::{WriteError, now, reals, update};
use crate::doc::pdf::structure::{resolve, string};
use crate::doc::pdf::{self, SIGNATURE_STAMP, encode};
use crate::doc::{Note, Rect};

#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    pub field: Option<String>,
    pub page: usize,
    pub rect: Rect,
    pub strokes: Vec<Vec<(f32, f32)>>,
}

pub fn fill(
    path: &Path, values: &[(String, String)], signatures: &[Signature], notes: Option<&[Note]>, target: &Path,
) -> Result<(), WriteError> {
    update(path, target, |doc| {
        if let Some(notes) = notes {
            write_notes(doc, notes);
        }
        let (form, named) = named_fields(doc);
        if values.iter().any(|(name, value)| {
            !matches!(value.as_str(), "" | "false") && !named.iter().any(|(_, known)| known == name)
        }) {
            return Err(WriteError::Unreadable);
        }
        if set_values(doc, &named, values) {
            let set_need = |dict: &mut Dictionary| dict.set("NeedAppearances", Object::Boolean(true));
            match form {
                Some(id) => {
                    if let Ok(dict) = doc.get_dictionary_mut(id) {
                        set_need(dict);
                    }
                }
                None => {
                    if let Ok(catalog) = doc.catalog_mut()
                        && let Ok(Object::Dictionary(form)) = catalog.get_mut(b"AcroForm")
                    {
                        set_need(form);
                    }
                }
            }
        }
        for signature in signatures {
            stamp(doc, signature)?;
        }
        Ok(())
    })
}

pub(super) fn named_fields(doc: &Document) -> (Option<ObjectId>, Vec<(ObjectId, String)>) {
    let form = doc.catalog().ok().and_then(|c| c.get(b"AcroForm").ok()).and_then(|f| f.as_reference().ok());
    let root_fields = match form {
        Some(id) => doc.get_dictionary(id).ok().and_then(|f| f.get(b"Fields").ok()).cloned(),
        None => doc
            .catalog()
            .ok()
            .and_then(|c| c.get(b"AcroForm").ok())
            .and_then(|f| f.as_dict().ok())
            .and_then(|f| f.get(b"Fields").ok())
            .cloned(),
    };
    let mut stack: Vec<(ObjectId, String)> = root_fields
        .and_then(|f| resolve(doc, &f).as_array().ok().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|f| f.as_reference().ok())
        .map(|id| (id, String::new()))
        .collect();
    let mut named: Vec<(ObjectId, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    while let Some((id, prefix)) = stack.pop() {
        // A damaged form may list a field among its own kids.
        if !seen.insert(id) {
            continue;
        }
        let Ok(dict) = doc.get_dictionary(id) else {
            continue;
        };
        let part = string(doc, dict, b"T");
        let name = if prefix.is_empty() {
            part.clone()
        } else if part.is_empty() {
            prefix.clone()
        } else {
            format!("{prefix}.{part}")
        };
        let kids = kids_of(doc, dict);
        let has_named_kids = kids.iter().any(|k| doc.get_dictionary(*k).is_ok_and(|d| d.has(b"T")));
        if has_named_kids {
            stack.extend(kids.into_iter().map(|k| (k, name.clone())));
        } else {
            named.push((id, name));
        }
    }
    (form, named)
}

fn kids_of(doc: &Document, dict: &Dictionary) -> Vec<ObjectId> {
    dict.get(b"Kids")
        .and_then(|kids| resolve(doc, kids).as_array())
        .map(|kids| kids.iter().filter_map(|kid| kid.as_reference().ok()).collect())
        .unwrap_or_default()
}

fn on_states(doc: &Document, widget: ObjectId) -> Vec<Vec<u8>> {
    let resolve = |object: &Object| match object {
        Object::Reference(id) => doc.get_object(*id).ok().cloned(),
        other => Some(other.clone()),
    };
    doc.get_dictionary(widget)
        .ok()
        .and_then(|w| w.get(b"AP").ok())
        .and_then(resolve)
        .and_then(|ap| ap.as_dict().ok().and_then(|ap| ap.get(b"N").ok()).and_then(resolve))
        .and_then(|n| n.as_dict().ok().map(|n| n.iter().map(|(state, _)| state.clone()).collect::<Vec<_>>()))
        .unwrap_or_default()
        .into_iter()
        .filter(|state| state != b"Off")
        .collect()
}

type WidgetState = (ObjectId, Vec<u8>);

fn button_states(
    doc: &Document, widgets: &[ObjectId], radio: bool, value: &str,
) -> Option<(Vec<u8>, Vec<WidgetState>)> {
    let off = b"Off".to_vec();
    if radio {
        let chosen = value.as_bytes().to_vec();
        let picked = !value.is_empty() && value != "Off";
        let offered: Vec<Vec<Vec<u8>>> = widgets.iter().map(|w| on_states(doc, *w)).collect();
        if picked && !offered.iter().any(|states| states.contains(&chosen)) {
            return None;
        }
        let states = widgets
            .iter()
            .zip(&offered)
            .map(|(w, states)| (*w, if picked && states.contains(&chosen) { chosen.clone() } else { off.clone() }))
            .collect();
        return Some((if picked { chosen } else { off }, states));
    }
    let on = value == "true";
    let state_of = |w: ObjectId| {
        if on { on_states(doc, w).into_iter().next().unwrap_or_else(|| b"Yes".to_vec()) } else { off.clone() }
    };
    let states: Vec<(ObjectId, Vec<u8>)> = widgets.iter().map(|w| (*w, state_of(*w))).collect();
    let field = states.first().map_or_else(|| if on { b"Yes".to_vec() } else { off.clone() }, |(_, s)| s.clone());
    Some((field, states))
}

pub(super) fn set_values(doc: &mut Document, named: &[(ObjectId, String)], values: &[(String, String)]) -> bool {
    let mut changed = false;
    for (id, name) in named {
        let id = *id;
        let Some((_, value)) = values.iter().find(|(n, _)| n == name) else {
            continue;
        };
        let kind = inherited(doc, id, b"FT").and_then(|f| f.as_name().ok()).map(<[u8]>::to_vec);
        let flags = inherited(doc, id, b"Ff").and_then(|f| f.as_i64().ok()).unwrap_or(0);
        let current =
            doc.get_dictionary(id).ok().and_then(|d| d.get(b"V").ok()).map(|value| resolve(doc, value).clone());
        let kids = doc.get_dictionary(id).map(|dict| kids_of(doc, dict)).unwrap_or_default();
        if kind.as_deref() == Some(b"Btn") {
            let widgets = if kids.is_empty() { vec![id] } else { kids };
            let Some((state, states)) = button_states(doc, &widgets, flags & (1 << 15) != 0, value) else {
                continue;
            };
            let was = match &current {
                Some(Object::Name(name)) => name.clone(),
                _ => b"Off".to_vec(),
            };
            if was == state {
                continue;
            }
            changed = true;
            if let Ok(dict) = doc.get_dictionary_mut(id) {
                dict.set("V", Object::Name(state));
            }
            for (widget, state) in states {
                if let Ok(dict) = doc.get_dictionary_mut(widget) {
                    dict.set("AS", Object::Name(state));
                }
            }
        } else {
            let was = match &current {
                Some(Object::String(bytes, _)) => pdf::decode(bytes),
                _ => String::new(),
            };
            if was == *value {
                continue;
            }
            changed = true;
            if let Ok(dict) = doc.get_dictionary_mut(id) {
                dict.set("V", Object::String(encode(value), lopdf::StringFormat::Literal));
                dict.remove(b"AP");
            }
            for kid in kids {
                if let Ok(dict) = doc.get_dictionary_mut(kid) {
                    dict.remove(b"AP");
                }
            }
        }
    }
    changed
}

fn stamp(doc: &mut Document, signature: &Signature) -> Result<(), WriteError> {
    let page = *doc.get_pages().values().nth(signature.page).ok_or(WriteError::Unreadable)?;
    let marker = signature.field.as_ref().map(|field| format!("{SIGNATURE_STAMP}{field}"));
    let geometry = geometry(doc, page);
    let bounds = geometry.rect(&signature.rect);
    let (w, h) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
    let mut ops = String::from("q 0.106 0.102 0.09 RG 1.6 w 1 J 1 j\n");
    for stroke in &signature.strokes {
        for (index, (u, v)) in stroke.iter().enumerate() {
            let (x, y) = geometry.to_pdf(*u, *v);
            let (x, y) = (x - bounds[0], y - bounds[1]);
            let _ = writeln!(ops, "{x:.2} {y:.2} {}", if index == 0 { "m" } else { "l" });
        }
        ops.push_str("S\n");
    }
    ops.push_str("Q\n");
    let form = Stream::new(
        dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => reals([0.0, 0.0, w, h]) },
        ops.into_bytes(),
    );
    let form = doc.add_object(form);
    let annot = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Stamp",
        "Rect" => reals(bounds),
        "F" => 4,
        "Name" => "Signature",
        "M" => Object::string_literal(now()),
        "AP" => dictionary! { "N" => form },
        "P" => page,
    });
    if let (Some(marker), Ok(dict)) = (&marker, doc.get_dictionary_mut(annot)) {
        dict.set("NM", Object::String(encode(marker), lopdf::StringFormat::Literal));
    }
    let earlier = |item: &Object| {
        let Ok(id) = item.as_reference() else {
            return false;
        };
        doc.get_dictionary(id).ok().and_then(|d| d.get(b"NM").ok()).is_some_and(|nm| match nm {
            Object::String(bytes, _) => marker.as_ref().is_some_and(|m| pdf::decode(bytes) == *m),
            _ => false,
        })
    };
    let (holder, raw) = annotations_of(doc, page);
    let mut annots: Vec<Object> = raw.into_iter().filter(|item| !earlier(item)).collect();
    annots.push(Object::Reference(annot));
    match holder {
        Some(array) => {
            doc.objects.insert(array, Object::Array(annots));
        }
        None => {
            doc.get_dictionary_mut(page).map_err(|_| WriteError::Unreadable)?.set("Annots", Object::Array(annots));
        }
    }
    Ok(())
}
