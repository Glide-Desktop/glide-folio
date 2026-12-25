mod form;
mod geometry;
mod notes;
mod organize;
#[cfg(test)]
mod tests;

use std::path::Path;

use lopdf::{Document, IncrementalDocument, Object, ObjectId};

pub use self::form::{Signature, fill};
pub use self::geometry::{Geometry, geometry};
pub use self::notes::save_notes;
pub use self::organize::{PageOp, PageSource, organize};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    Unreadable,
    Encrypted,
    Io(String),
}

fn load_bytes(path: &Path) -> Result<(Vec<u8>, Document), WriteError> {
    let bytes = std::fs::read(path).map_err(|e| WriteError::Io(e.to_string()))?;
    let doc = Document::load_mem(&bytes).map_err(|_| WriteError::Unreadable)?;
    if doc.is_encrypted() || doc.trailer.get(b"Encrypt").is_ok() {
        return Err(WriteError::Encrypted);
    }
    Ok((bytes, doc))
}

fn load(path: &Path) -> Result<Document, WriteError> {
    load_bytes(path).map(|(_, doc)| doc)
}

fn store(doc: &mut Document, target: &Path) -> Result<(), WriteError> {
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).map_err(|e| WriteError::Io(e.to_string()))?;
    write_file(&bytes, target)
}

fn write_file(bytes: &[u8], target: &Path) -> Result<(), WriteError> {
    use std::io::Write as _;
    // Saving through a link must change the file it points to, not replace the link.
    let real = std::fs::canonicalize(target);
    let target = real.as_deref().unwrap_or(target);
    let dir = target.parent().unwrap_or_else(|| Path::new("."));
    let name = super::name_of(target);
    let partial = dir.join(format!(".{name}.folio-{}", std::process::id()));
    let written = std::fs::File::create(&partial).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(WriteError::Io(error.to_string()));
    }
    if let Ok(meta) = std::fs::metadata(target) {
        let _ = std::fs::set_permissions(&partial, meta.permissions());
    }
    std::fs::rename(&partial, target).map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        WriteError::Io(e.to_string())
    })
}

fn update(
    path: &Path, target: &Path, edit: impl FnOnce(&mut Document) -> Result<(), WriteError>,
) -> Result<(), WriteError> {
    let (bytes, previous) = load_bytes(path)?;
    let mut doc = previous.clone();
    edit(&mut doc)?;
    if previous.xref_start == 0 {
        return store(&mut doc, target);
    }
    let mut revision = IncrementalDocument::create_from(bytes, previous);
    let changed: Vec<(ObjectId, Object)> = doc
        .objects
        .into_iter()
        .filter(|(id, object)| revision.get_prev_documents().objects.get(id) != Some(object))
        .collect();
    for (id, object) in changed {
        revision.new_document.set_object(id, object);
    }
    revision.new_document.max_id = revision.new_document.max_id.max(doc.max_id);
    let mut out = Vec::new();
    revision.save_to(&mut out).map_err(|e| WriteError::Io(e.to_string()))?;
    write_file(&out, target)
}

fn now() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil(days);
    format!("D:{y:04}{m:02}{d:02}{:02}{:02}{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

pub(crate) fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn reals(values: impl IntoIterator<Item = f32>) -> Object {
    Object::Array(values.into_iter().map(Object::from).collect())
}
