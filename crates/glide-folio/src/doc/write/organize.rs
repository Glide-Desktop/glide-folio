use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use lopdf::{Dictionary, Document, Object, ObjectId};

use super::geometry::inherited;
use super::notes::annotations_of;
use super::{WriteError, load, store};
use crate::doc::pdf::{self, encode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageSource {
    Here(usize),
    Other(PathBuf, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageOp {
    pub source: PageSource,
    pub rotate: i64,
}

const INHERITABLE: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];

struct Imported {
    ids: std::ops::RangeInclusive<u32>,
    resources: Option<Dictionary>,
    appearance: Option<Object>,
}

fn resolved_dict(doc: &Document, object: Option<&Object>) -> Option<Dictionary> {
    match object? {
        Object::Reference(id) => doc.get_dictionary(*id).ok().cloned(),
        Object::Dictionary(dict) => Some(dict.clone()),
        _ => None,
    }
}

fn absorb(doc: &mut Document, other: Document) -> (Vec<ObjectId>, Imported) {
    let mut other = other;
    let first = doc.max_id + 1;
    other.renumber_objects_with(first);
    let pages: Vec<ObjectId> = other.get_pages().values().copied().collect();
    flatten(&mut other, &pages);
    let form = resolved_dict(&other, other.catalog().ok().and_then(|c| c.get(b"AcroForm").ok()));
    let imported = Imported {
        ids: first..=other.max_id.max(first),
        resources: form.as_ref().and_then(|f| resolved_dict(&other, f.get(b"DR").ok())),
        appearance: form.as_ref().and_then(|f| f.get(b"DA").ok()).cloned(),
    };
    doc.max_id = doc.max_id.max(other.max_id);
    for (id, object) in other.objects {
        doc.objects.entry(id).or_insert(object);
    }
    (pages, imported)
}

fn flatten(doc: &mut Document, pages: &[ObjectId]) {
    for page in pages {
        let mut copied: Vec<(Vec<u8>, Object)> = Vec::new();
        for key in INHERITABLE {
            let has = doc.get_dictionary(*page).is_ok_and(|d| d.has(key));
            if !has && let Some(value) = inherited(doc, *page, key) {
                copied.push((key.to_vec(), value.clone()));
            }
        }
        if let Ok(dict) = doc.get_dictionary_mut(*page) {
            for (key, value) in copied {
                dict.set(key, value);
            }
        }
    }
}

pub fn organize(path: &Path, ops: &[PageOp], target: &Path) -> Result<(), WriteError> {
    let mut doc = load(path)?;
    let here: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    flatten(&mut doc, &here);
    let mut others: BTreeMap<PathBuf, Vec<ObjectId>> = BTreeMap::new();
    let mut imported: Vec<Imported> = Vec::new();
    for op in ops {
        if let PageSource::Other(other, _) = &op.source
            && !others.contains_key(other)
        {
            let loaded = load(other)?;
            let (ids, form) = absorb(&mut doc, loaded);
            others.insert(other.clone(), ids);
            imported.push(form);
        }
    }
    let root_pages = doc
        .catalog()
        .ok()
        .and_then(|c| c.get(b"Pages").ok())
        .and_then(|p| p.as_reference().ok())
        .ok_or(WriteError::Unreadable)?;
    let mut kids = Vec::new();
    let mut used = HashSet::new();
    for op in ops {
        let id = match &op.source {
            PageSource::Here(index) => here.get(*index).copied(),
            PageSource::Other(other, index) => others.get(other).and_then(|ids| ids.get(*index)).copied(),
        };
        let Some(mut id) = id else {
            continue;
        };
        if !used.insert(id) {
            let Ok(copy) = doc.get_dictionary(id).cloned() else {
                continue;
            };
            id = doc.add_object(copy);
        }
        if let Ok(dict) = doc.get_dictionary_mut(id) {
            let current = dict.get(b"Rotate").and_then(Object::as_i64).unwrap_or(0);
            dict.set("Rotate", (current + op.rotate).rem_euclid(360));
            dict.set("Parent", Object::Reference(root_pages));
        }
        kids.push(Object::Reference(id));
    }
    if kids.is_empty() {
        return Err(WriteError::Unreadable);
    }
    let count = kids.len() as i64;
    let kept: Vec<ObjectId> = kids.iter().filter_map(|kid| kid.as_reference().ok()).collect();
    let dict = doc.get_dictionary_mut(root_pages).map_err(|_| WriteError::Unreadable)?;
    dict.set("Kids", Object::Array(kids));
    dict.set("Count", count);
    for key in INHERITABLE {
        dict.remove(key);
    }
    let gone: HashSet<ObjectId> =
        here.iter().chain(others.values().flatten()).filter(|page| !kept.contains(page)).copied().collect();
    forget_pages(&mut doc, &gone);
    rebuild_fields(&mut doc, &kept, &imported);
    doc.prune_objects();
    store(&mut doc, target)
}

fn forget_pages(doc: &mut Document, gone: &HashSet<ObjectId>) {
    fn scrub(object: &mut Object, gone: &HashSet<ObjectId>) {
        match object {
            Object::Reference(id) if gone.contains(id) => *object = Object::Null,
            Object::Array(items) => items.iter_mut().for_each(|item| scrub(item, gone)),
            Object::Dictionary(dict) => dict.iter_mut().for_each(|(_, value)| scrub(value, gone)),
            Object::Stream(stream) => stream.dict.iter_mut().for_each(|(_, value)| scrub(value, gone)),
            _ => {}
        }
    }
    if gone.is_empty() {
        return;
    }
    for (id, object) in &mut doc.objects {
        if !gone.contains(id) {
            scrub(object, gone);
        }
    }
    let mut trailer = std::mem::take(&mut doc.trailer);
    trailer.iter_mut().for_each(|(_, value)| scrub(value, gone));
    doc.trailer = trailer;
}

fn is_widget(dict: &Dictionary) -> bool {
    dict.get(b"Subtype").ok().and_then(|s| s.as_name().ok()) == Some(b"Widget")
}

fn kid_ids(dict: &Dictionary) -> Option<Vec<ObjectId>> {
    dict.get(b"Kids")
        .ok()
        .and_then(|k| k.as_array().ok())
        .map(|k| k.iter().filter_map(|k| k.as_reference().ok()).collect())
}

fn prune_field(
    doc: &mut Document, id: ObjectId, placed: &HashSet<ObjectId>, visited: &mut HashSet<ObjectId>, depth: u8,
) -> bool {
    if depth > 32 || !visited.insert(id) {
        return false;
    }
    let Ok(dict) = doc.get_dictionary(id) else {
        return false;
    };
    let widget = is_widget(dict);
    let Some(kids) = kid_ids(dict).filter(|kids| !kids.is_empty()) else {
        return !widget || placed.contains(&id);
    };
    let kept: Vec<ObjectId> =
        kids.iter().copied().filter(|kid| prune_field(doc, *kid, placed, visited, depth + 1)).collect();
    if kept.is_empty() {
        return false;
    }
    if kept.len() != kids.len()
        && let Ok(dict) = doc.get_dictionary_mut(id)
    {
        dict.set("Kids", Object::Array(kept.into_iter().map(Object::Reference).collect()));
    }
    true
}

fn field_root(doc: &Document, widget: ObjectId) -> ObjectId {
    let mut current = widget;
    for _ in 0..32 {
        let parent =
            doc.get_dictionary(current).ok().and_then(|d| d.get(b"Parent").ok()).and_then(|p| p.as_reference().ok());
        match parent {
            Some(parent) if doc.get_dictionary(parent).is_ok() => current = parent,
            _ => break,
        }
    }
    current
}

fn field_name(doc: &Document, field: ObjectId) -> String {
    match doc.get_dictionary(field).ok().and_then(|d| d.get(b"T").ok()) {
        Some(Object::String(bytes, _)) => pdf::decode(bytes),
        _ => String::new(),
    }
}

fn adopt(doc: &mut Document, root: ObjectId, source: &Imported, names: &mut HashSet<String>) {
    let name = field_name(doc, root);
    let Ok(dict) = doc.get_dictionary_mut(root) else {
        return;
    };
    if !dict.has(b"DA")
        && let Some(appearance) = &source.appearance
    {
        dict.set("DA", appearance.clone());
    }
    if name.is_empty() {
        return;
    }
    let mut unique = name.clone();
    let mut n = 2;
    while names.contains(&unique) {
        unique = format!("{name} ({n})");
        n += 1;
    }
    if unique != name {
        dict.set("T", Object::String(encode(&unique), lopdf::StringFormat::Literal));
    }
    names.insert(unique);
}

fn merge_resources(doc: &Document, form: &mut Dictionary, imported: &[Imported]) {
    if imported.iter().all(|source| source.resources.is_none()) {
        return;
    }
    let mut resources = resolved_dict(doc, form.get(b"DR").ok()).unwrap_or_default();
    for extra in imported.iter().filter_map(|source| source.resources.as_ref()) {
        for (category, value) in extra {
            let Some(entries) = resolved_dict(doc, Some(value)) else {
                continue;
            };
            let mut current = resolved_dict(doc, resources.get(category).ok()).unwrap_or_default();
            for (name, entry) in &entries {
                if !current.has(name) {
                    current.set(name.clone(), entry.clone());
                }
            }
            resources.set(category.clone(), Object::Dictionary(current));
        }
    }
    form.set("DR", Object::Dictionary(resources));
}

fn rebuild_fields(doc: &mut Document, kept: &[ObjectId], imported: &[Imported]) {
    let placed: HashSet<ObjectId> = kept
        .iter()
        .flat_map(|page| annotations_of(doc, *page).1)
        .filter_map(|item| item.as_reference().ok())
        .filter(|id| doc.get_dictionary(*id).is_ok_and(is_widget))
        .collect();
    let form = doc.catalog().ok().and_then(|c| c.get(b"AcroForm").ok()).cloned();
    let form_id = form.as_ref().and_then(|f| f.as_reference().ok());
    let form_dict = match (&form, form_id) {
        (_, Some(id)) => doc.get_dictionary(id).ok().cloned(),
        (Some(Object::Dictionary(dict)), None) => Some(dict.clone()),
        _ => None,
    };
    if form_dict.is_none() && placed.is_empty() {
        return;
    }
    let roots: Vec<ObjectId> = match form_dict.as_ref().and_then(|f| f.get(b"Fields").ok()) {
        Some(Object::Reference(id)) => doc
            .get_object(*id)
            .ok()
            .and_then(|o| o.as_array().ok())
            .map(|items| items.iter().filter_map(|item| item.as_reference().ok()).collect())
            .unwrap_or_default(),
        Some(Object::Array(items)) => items.iter().filter_map(|item| item.as_reference().ok()).collect(),
        _ => Vec::new(),
    };
    let mut visited = HashSet::new();
    let mut fields: Vec<ObjectId> = Vec::new();
    for root in roots {
        if prune_field(doc, root, &placed, &mut visited, 0) {
            fields.push(root);
        }
    }
    let mut names: HashSet<String> = fields.iter().map(|field| field_name(doc, *field)).collect();
    let mut extra: Vec<ObjectId> = placed.iter().map(|widget| field_root(doc, *widget)).collect();
    extra.sort_unstable();
    extra.dedup();
    for root in extra {
        if !fields.contains(&root) && prune_field(doc, root, &placed, &mut visited, 0) {
            if let Some(source) = imported.iter().find(|source| source.ids.contains(&root.0)) {
                adopt(doc, root, source, &mut names);
            }
            fields.push(root);
        }
    }
    let mut dict = form_dict.unwrap_or_default();
    merge_resources(doc, &mut dict, imported);
    dict.set("Fields", Object::Array(fields.into_iter().map(Object::Reference).collect()));
    match form_id {
        Some(id) => {
            doc.objects.insert(id, Object::Dictionary(dict));
        }
        None => {
            if let Ok(catalog) = doc.catalog_mut() {
                catalog.set("AcroForm", Object::Dictionary(dict));
            }
        }
    }
}
