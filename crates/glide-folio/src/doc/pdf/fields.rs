use std::collections::HashMap;

use hayro::kurbo::Affine;
use lopdf::{Document, Object, ObjectId};

use super::structure::{map_rect, rect_of, resolve, string};
use super::{date, decode};
use crate::doc::{Choice, Field, FieldKind, Rect};

pub(super) struct Scan<'a> {
    pub(super) doc: &'a Document,
    pub(super) page_of: &'a dyn Fn(ObjectId) -> Option<usize>,
    pub(super) widget_pages: &'a HashMap<ObjectId, usize>,
    pub(super) transforms: &'a [Affine],
    pub(super) content_end: usize,
}

fn appearance_states(doc: &Document, widget: &lopdf::Dictionary) -> Vec<String> {
    widget
        .get(b"AP")
        .ok()
        .map(|ap| resolve(doc, ap))
        .and_then(|ap| ap.as_dict().ok())
        .and_then(|ap| ap.get(b"N").ok())
        .map(|n| resolve(doc, n))
        .and_then(|n| n.as_dict().ok())
        .map(|n| {
            n.iter()
                .map(|(state, _)| String::from_utf8_lossy(state).into_owned())
                .filter(|state| state != "Off")
                .collect()
        })
        .unwrap_or_default()
}

fn signature_changed(doc: &Document, signature: &lopdf::Dictionary, content_end: usize) -> bool {
    let range: Vec<i64> = signature
        .get(b"ByteRange")
        .ok()
        .map(|r| resolve(doc, r))
        .and_then(|r| r.as_array().ok())
        .map(|r| r.iter().filter_map(|v| resolve(doc, v).as_i64().ok()).collect())
        .unwrap_or_default();
    let [_, _, from, length] = range[..] else {
        return true;
    };
    usize::try_from(from.saturating_add(length)).map_or(true, |end| end < content_end)
}

fn field_flags(doc: &Document, field: &lopdf::Dictionary) -> i64 {
    let mut current = field;
    for _ in 0..32 {
        if let Ok(flags) = current.get(b"Ff").map(|f| resolve(doc, f)).and_then(Object::as_i64) {
            return flags;
        }
        let Some(parent) =
            current.get(b"Parent").ok().and_then(|p| p.as_reference().ok()).and_then(|p| doc.get_dictionary(p).ok())
        else {
            return 0;
        };
        current = parent;
    }
    0
}

fn widget_page(scan: &Scan<'_>, id: ObjectId, widget: &lopdf::Dictionary) -> Option<usize> {
    widget
        .get(b"P")
        .ok()
        .and_then(|p| p.as_reference().ok())
        .and_then(scan.page_of)
        .or_else(|| scan.widget_pages.get(&id).copied())
}

fn button_kind(
    scan: &Scan<'_>, widgets: &[ObjectId], page: usize, flags: i64, value: &mut String,
) -> Option<FieldKind> {
    if flags & (1 << 16) != 0 {
        return None;
    }
    if flags & (1 << 15) == 0 {
        return Some(FieldKind::Check(!value.is_empty() && value != "Off"));
    }
    let doc = scan.doc;
    let transform = scan.transforms.get(page).copied()?;
    let mut states: Vec<(String, Rect)> = Vec::new();
    for id in widgets {
        let Ok(widget) = doc.get_dictionary(*id) else {
            continue;
        };
        if widget_page(scan, *id, widget).is_some_and(|on| on != page) {
            continue;
        }
        let Some(rect) = rect_of(doc, widget).map(|rect| map_rect(transform, rect)) else {
            continue;
        };
        for state in appearance_states(doc, widget) {
            if !states.iter().any(|(known, _)| *known == state) {
                states.push((state, rect));
            }
        }
    }
    if value == "Off" {
        value.clear();
    }
    Some(FieldKind::Radio(states))
}

fn choices(doc: &Document, field: &lopdf::Dictionary) -> Vec<Choice> {
    let Some(items) = field.get(b"Opt").ok().map(|o| resolve(doc, o)).and_then(|o| o.as_array().ok()) else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| match resolve(doc, item) {
            Object::String(bytes, _) => {
                let text = decode(bytes);
                Some(Choice { value: text.clone(), label: text })
            }
            Object::Array(pair) => {
                let part = |at: usize| pair.get(at).map(|p| resolve(doc, p)).and_then(|p| p.as_str().ok()).map(decode);
                let value = part(0)?;
                let label = part(1).unwrap_or_else(|| value.clone());
                Some(Choice { value, label })
            }
            _ => None,
        })
        .collect()
}

pub(super) fn collect_field(
    scan: &Scan<'_>, id: ObjectId, prefix: &str, inherited: Option<&[u8]>, out: &mut Vec<Field>, depth: u8,
) {
    let doc = scan.doc;
    let Ok(dict) = doc.get_dictionary(id) else {
        return;
    };
    if depth > 12 {
        return;
    }
    let part = string(doc, dict, b"T");
    let name = if prefix.is_empty() {
        part
    } else if part.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix}.{part}")
    };
    let kind_name: Option<Vec<u8>> = dict
        .get(b"FT")
        .ok()
        .and_then(|f| f.as_name().ok())
        .map(<[u8]>::to_vec)
        .or_else(|| inherited.map(<[u8]>::to_vec));
    if let Ok(kids) = dict.get(b"Kids").map(|k| resolve(doc, k)).and_then(Object::as_array) {
        let fields_below =
            kids.iter().filter_map(|k| k.as_reference().ok()).any(|k| doc.get_dictionary(k).is_ok_and(|d| d.has(b"T")));
        if fields_below {
            for kid in kids.iter().filter_map(|k| k.as_reference().ok()) {
                collect_field(scan, kid, &name, kind_name.as_deref(), out, depth + 1);
            }
            return;
        }
    }
    let Some(kind_name) = kind_name else {
        return;
    };
    let widgets: Vec<ObjectId> = dict
        .get(b"Kids")
        .map(|k| resolve(doc, k))
        .and_then(Object::as_array)
        .map(|kids| kids.iter().filter_map(|k| k.as_reference().ok()).collect())
        .unwrap_or_default();
    let (widget_id, widget) =
        widgets.first().and_then(|k| doc.get_dictionary(*k).ok().map(|d| (*k, d))).unwrap_or((id, dict));
    let page = widget_page(scan, widget_id, widget).unwrap_or(0);
    let rect = rect_of(doc, widget)
        .zip(scan.transforms.get(page))
        .map(|(rect, transform)| map_rect(*transform, rect))
        .unwrap_or_default();
    let flags = field_flags(doc, dict);
    let mut value = string(doc, dict, b"V");
    let kind = match kind_name.as_slice() {
        b"Btn" => {
            let Some(kind) = button_kind(scan, &widgets, page, flags, &mut value) else {
                return;
            };
            kind
        }
        b"Ch" => FieldKind::Choice(choices(doc, dict)),
        b"Sig" => {
            let signature = dict.get(b"V").ok().map(|v| resolve(doc, v)).and_then(|v| v.as_dict().ok());
            FieldKind::Signature {
                signed: signature.is_some(),
                signer: signature.map(|s| string(doc, s, b"Name")).unwrap_or_default(),
                when: signature.map(|s| date(&string(doc, s, b"M"))).unwrap_or_default(),
                changed: signature.is_some_and(|s| signature_changed(doc, s, scan.content_end)),
                stamped: false,
            }
        }
        _ => FieldKind::Text,
    };
    let label = string(doc, dict, b"TU");
    out.push(Field {
        label: if label.is_empty() { name.clone() } else { label },
        name,
        kind,
        value,
        page,
        rect,
        required: flags & 2 != 0,
    });
}
