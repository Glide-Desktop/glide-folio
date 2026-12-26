use glide_sdk::Shell;
use iced::Task;

use super::{After, App, Message, later};
use crate::doc::FieldKind;
use crate::doc::write::{self, Signature};
use crate::i18n::Key;
use crate::reader::{Signing, Stamp, fit_strokes, free_rect};

#[derive(Debug, Clone)]
pub enum Form {
    Mode(bool),
    Value(String, String),
    Toggle(String),
    Sign(Option<usize>),
    Stroke(Vec<(f32, f32)>),
    Erase,
    SignCancel,
    Place,
    Drop(usize, f32, f32),
    Clear,
    Save,
    Saved(u64, Result<FormSent, String>, After),
}

/// The values, stamps and notes a form save was started with.
type FormSent = (std::collections::HashMap<String, String>, Vec<Stamp>, Vec<crate::doc::Note>);

impl App {
    pub fn form(&mut self, message: Form, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        match message {
            Form::Mode(on) => {
                doc.form = on;
                doc.memory.side = true;
            }
            Form::Value(name, value) => {
                doc.values.insert(name, value);
            }
            Form::Toggle(name) => {
                let on = doc.values.get(&name).is_some_and(|v| v == "true");
                doc.values.insert(name, (!on).to_string());
            }
            Form::Sign(field) => self.start_signing(field, shell),
            Form::Stroke(points) => {
                if let Some(signing) = doc.signing.as_mut() {
                    signing.strokes.push(points);
                }
            }
            Form::Erase => {
                if let Some(signing) = doc.signing.as_mut() {
                    signing.strokes.clear();
                }
            }
            Form::SignCancel => {
                doc.signing = None;
                doc.placing = None;
            }
            Form::Place => self.place_signature(),
            Form::Drop(page, x, y) => {
                if let Some(strokes) = doc.placing.take() {
                    let rect = free_rect(&strokes, doc.size(page), x, y);
                    doc.stamps.push(Stamp { field: None, page, rect, strokes: fit_strokes(&strokes, rect) });
                    doc.form = true;
                }
            }
            Form::Clear => {
                for field in &doc.opened.fields {
                    let empty =
                        if matches!(field.kind, FieldKind::Check(_)) { "false".to_string() } else { String::new() };
                    doc.values.insert(field.name.clone(), empty);
                }
                doc.stamps.clear();
            }
            Form::Save => return self.save_form(After::Stay, shell),
            Form::Saved(generation, result, after) => return self.form_saved(generation, result, after, shell),
        }
        Task::none()
    }

    fn start_signing(&mut self, field: Option<usize>, shell: &mut Shell<Message>) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        if !doc.editable() {
            shell.toast(self.t(Key::EncryptedSave));
            return;
        }
        doc.placing = None;
        doc.tool = None;
        doc.signing = Some(Signing { field, strokes: Vec::new() });
    }

    fn place_signature(&mut self) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        let Some(signing) = doc.signing.take() else {
            return;
        };
        if signing.strokes.iter().all(|stroke| stroke.len() < 2) {
            return;
        }
        let Some(index) = signing.field else {
            doc.placing = Some(signing.strokes);
            return;
        };
        let Some(field) = doc.opened.fields.get(index) else {
            return;
        };
        let stamp = Stamp {
            field: Some(index),
            page: field.page,
            rect: field.rect,
            strokes: fit_strokes(&signing.strokes, field.rect),
        };
        doc.stamps.retain(|stamp| stamp.field != Some(index));
        doc.stamps.push(stamp);
    }

    fn form_saved(
        &mut self, generation: u64, result: Result<FormSent, String>, after: After, shell: &mut Shell<Message>,
    ) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if doc.generation != generation {
            return Task::none();
        }
        let Ok((values, stamps, notes)) = result else {
            shell.toast(self.t(Key::SaveFailed));
            return Task::none();
        };
        if doc.values != values || doc.stamps != stamps || doc.notes != notes || doc.draft.is_some() {
            // Edited during the save: keep the edits instead of reloading, and forget what is already on disk.
            doc.stamps.retain(|stamp| !stamps.contains(stamp));
            doc.saved = notes;
            return if after == After::Stay { Task::none() } else { self.leave(after, shell) };
        }
        if after == After::Stay {
            let path = doc.path.clone();
            return self.load(path, self.password.clone());
        }
        self.proceed(after, shell)
    }

    pub(super) fn pending_signatures(&self) -> Vec<Signature> {
        let Some(doc) = self.doc.as_ref() else {
            return Vec::new();
        };
        doc.stamps
            .iter()
            .map(|stamp| Signature {
                field: stamp.field.and_then(|f| doc.opened.fields.get(f)).map(|f| f.name.clone()),
                page: stamp.page,
                rect: stamp.rect,
                strokes: stamp.strokes.clone(),
            })
            .collect()
    }

    pub(super) fn save_form(&mut self, after: After, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        if !doc.editable() {
            shell.toast(self.t(Key::EncryptedSave));
            return Task::none();
        }
        let values: Vec<(String, String)> = doc.values.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let signatures = self.pending_signatures();
        let notes = doc.dirty().then(|| doc.notes.clone());
        let (path, generation) = (doc.path.clone(), doc.generation);
        let sent = (doc.values.clone(), doc.stamps.clone(), doc.notes.clone());
        later(
            move || {
                write::fill(&path, &values, &signatures, notes.as_deref(), &path).map_err(|e| format!("{e:?}"))?;
                Ok(sent)
            },
            move |result| Message::Form(Form::Saved(generation, result, after.clone())),
        )
    }
}
