use std::fmt::Write as _;
use std::path::PathBuf;

use glide_sdk::Shell;
use iced::Task;

use super::{After, App, Message, iso_now, later, save_dialog};
use crate::doc::write::{self, WriteError};
use crate::doc::{Hue, Mark, Note, Rect, name_of, stem_of, text};
use crate::i18n::{Key, fill};
use crate::reader::Tool;

#[derive(Debug, Clone)]
pub enum NoteMsg {
    Tool(Option<Tool>),
    Hue(Hue),
    Click(usize, f32, f32),
    Selected(usize, Vec<usize>),
    Stroke(usize, Vec<(f32, f32)>),
    Clear,
    Mark(Mark),
    Comment,
    CopySelection,
    FindSelection,
    WebSearch,
    Draft(String),
    DraftSave,
    DraftCancel,
    Focus(u64),
    Edit(u64),
    Remove(u64),
    Undo,
    Save,
    SaveThen(After),
    Saved(u64, Result<(Vec<Note>, Vec<Note>), String>, After),
    Discard(After),
    Export,
    Exported(PathBuf),
    Bookmark,
    BookmarkRemove(usize),
    BookmarkGo(usize),
    Commented(bool),
}

fn search_url(query: &str) -> String {
    let mut out = String::from("https://duckduckgo.com/?q=");
    for byte in query.bytes() {
        if byte.is_ascii_alphanumeric() {
            out.push(char::from(byte));
        } else if byte == b' ' {
            out.push('+');
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[must_use]
pub fn markdown(name: &str, notes: &[Note], labels: &[String]) -> String {
    let mut out = format!("# {name}\n");
    let mut sorted: Vec<&Note> = notes.iter().collect();
    sorted.sort_by(|a, b| {
        a.page.cmp(&b.page).then(a.rects.first().map_or(0.0, |r| r.y).total_cmp(&b.rects.first().map_or(0.0, |r| r.y)))
    });
    let mut page = None;
    for note in sorted {
        if page != Some(note.page) {
            let label = labels.get(note.page).cloned().unwrap_or_else(|| (note.page + 1).to_string());
            let _ = write!(out, "\n## {label}\n\n");
            page = Some(note.page);
        }
        if !note.quote.is_empty() {
            let _ = writeln!(out, "> {}", note.quote);
        }
        if !note.comment.is_empty() {
            if !note.quote.is_empty() {
                out.push('\n');
            }
            let _ = writeln!(out, "{}", note.comment);
        }
        out.push('\n');
    }
    out
}

impl App {
    pub fn note(&mut self, message: NoteMsg, shell: &mut Shell<Message>) -> Task<Message> {
        let author = self.t(Key::You);
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        let adds = match &message {
            NoteMsg::Tool(Some(tool)) => *tool != Tool::Select,
            NoteMsg::Mark(_) | NoteMsg::Comment => true,
            _ => false,
        };
        if adds && !doc.keeps_notes() {
            doc.tool = None;
            shell.toast(self.t(Key::NotesUnsupported));
            return Task::none();
        }
        match message {
            NoteMsg::Tool(tool) => {
                doc.tool = tool;
                doc.selection = None;
            }
            NoteMsg::Hue(hue) => doc.recolour(hue),
            NoteMsg::Click(page, x, y) => return self.click_page(page, x, y),
            NoteMsg::Selected(page, words) => doc.select_words(page, words, author, &iso_now()),
            NoteMsg::Stroke(page, points) => {
                if doc.tool == Some(Tool::Ink) {
                    let blank = doc.blank_note(page, Mark::Ink, author, &iso_now());
                    doc.add_note(Note { strokes: vec![points], ..blank });
                }
            }
            NoteMsg::Clear => {
                doc.selection = None;
                doc.focus = None;
                doc.hover = None;
            }
            NoteMsg::Mark(mark) => {
                if let Some(note) = doc.note_from_selection(mark, author, &iso_now()) {
                    doc.add_note(note);
                }
                doc.selection = None;
            }
            NoteMsg::Comment => return self.comment_selection(),
            NoteMsg::CopySelection => return self.copy_selection(shell),
            NoteMsg::FindSelection => return self.find(super::FindMsg::Open),
            NoteMsg::WebSearch => self.search_web(),
            NoteMsg::Draft(text) => {
                if let Some((_, draft)) = doc.draft.as_mut() {
                    *draft = text;
                }
            }
            NoteMsg::DraftSave => doc.save_draft(iso_now()),
            NoteMsg::DraftCancel => doc.cancel_draft(),
            NoteMsg::Focus(id) => {
                doc.focus = Some(id);
                let page = doc.notes.iter().find(|n| n.id == id).map(|n| n.page);
                return page.map_or_else(Task::none, |page| self.read(super::Read::Go(page), shell));
            }
            NoteMsg::Edit(id) => {
                let current = doc.notes.iter().find(|n| n.id == id).map(|n| n.comment.clone()).unwrap_or_default();
                doc.draft = Some((id, current));
                return iced::widget::operation::focus(crate::view::DRAFT_ID);
            }
            NoteMsg::Remove(id) => doc.remove_note(id),
            NoteMsg::Undo => {
                if let Some(previous) = doc.undo.pop() {
                    doc.notes = previous;
                }
            }
            NoteMsg::Save => return self.save_notes(After::Stay, shell),
            NoteMsg::SaveThen(after) => {
                doc.save_draft(iso_now());
                return self.save_notes(after, shell);
            }
            NoteMsg::Saved(generation, result, after) => return self.notes_saved(generation, result, after, shell),
            NoteMsg::Discard(after) => {
                doc.notes = doc.saved.clone();
                return self.proceed(after, shell);
            }
            NoteMsg::Export => return self.choose_export(),
            NoteMsg::Exported(target) => return self.export_notes(target),
            NoteMsg::Bookmark => {
                self.add_bookmark();
                self.note_doc(false);
            }
            NoteMsg::BookmarkRemove(index) => {
                if index < doc.memory.bookmarks.len() {
                    doc.memory.bookmarks.remove(index);
                }
                self.note_doc(false);
            }
            NoteMsg::BookmarkGo(index) => {
                let page = doc.memory.bookmarks.get(index).map(|(_, p)| *p);
                return page.map_or_else(Task::none, |page| self.read(super::Read::Go(page), shell));
            }
            NoteMsg::Commented(on) => self.commented = on,
        }
        Task::none()
    }

    fn click_page(&mut self, page: usize, x: f32, y: f32) -> Task<Message> {
        let author = self.t(Key::You);
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if let Some(id) = doc.note_at(page, x, y) {
            doc.focus = Some(id);
            doc.selection = None;
            return Task::none();
        }
        if let Some(tool @ (Tool::Comment | Tool::Text)) = doc.tool {
            let mark = if tool == Tool::Comment { Mark::Comment } else { Mark::Text };
            let pin = 22.0 / doc.zoom().max(0.01);
            let (w, h) = if mark == Mark::Text { (180.0, 20.0) } else { (pin, pin) };
            let note = Note { rects: vec![Rect::new(x, y, w, h)], ..doc.blank_note(page, mark, author, &iso_now()) };
            doc.draft = Some((note.id, String::new()));
            doc.add_note(note);
            return iced::widget::operation::focus(crate::view::DRAFT_ID);
        }
        doc.selection = None;
        doc.focus = None;
        Task::none()
    }

    fn comment_selection(&mut self) -> Task<Message> {
        let author = self.t(Key::You);
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        let Some(note) = doc.note_from_selection(Mark::Highlight, author, &iso_now()) else {
            return Task::none();
        };
        doc.draft = Some((note.id, String::new()));
        doc.add_note(note);
        doc.selection = None;
        iced::widget::operation::focus(crate::view::DRAFT_ID)
    }

    fn copy_selection(&self, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let Some(selection) = &doc.selection else {
            return Task::none();
        };
        let quote = doc.texts.get(&selection.page).map(|t| text::quote(t, &selection.words)).unwrap_or_default();
        shell.toast(self.t(Key::Copied));
        iced::clipboard::write(quote)
    }

    fn search_web(&self) {
        if let Some(doc) = self.doc.as_ref()
            && let Some(selection) = &doc.selection
            && let Some(text) = doc.texts.get(&selection.page)
        {
            let _ = glide_sdk::system::open(&search_url(&text::quote(text, &selection.words)), crate::APP_ID);
        }
    }

    fn notes_saved(
        &mut self, generation: u64, result: Result<(Vec<Note>, Vec<Note>), String>, after: After,
        shell: &mut Shell<Message>,
    ) -> Task<Message> {
        let Some(doc) = self.doc.as_mut().filter(|d| d.generation == generation) else {
            return Task::none();
        };
        match result {
            Ok((sent, written)) => {
                if doc.notes != sent || doc.draft.is_some() {
                    doc.saved = sent;
                    return if after == After::Stay { Task::none() } else { self.leave(after, shell) };
                }
                doc.notes.clone_from(&written);
                doc.saved = written;
                doc.undo.clear();
                doc.focus = None;
                self.proceed(after, shell)
            }
            Err(reason) => {
                shell.toast(reason);
                Task::none()
            }
        }
    }

    fn choose_export(&self) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let stem = stem_of(&doc.path);
        save_dialog(
            self.t(Key::ExportMarkdown).trim_end_matches('…'),
            self.t(Key::Save),
            format!("{stem} — {}.md", self.t(Key::Notes).to_lowercase()),
            doc.path.parent().map(std::path::Path::to_path_buf),
            |path| Message::Note(NoteMsg::Exported(path)),
        )
    }

    fn export_notes(&self, target: PathBuf) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let text = markdown(&doc.name, &doc.notes, &doc.opened.labels);
        let done = fill(self.t(Key::SavedCopy), &[("name", &name_of(&target))]);
        let failed = self.t(Key::SaveFailed).to_string();
        later(
            move || crate::store::write_atomic(&target, &text).is_ok(),
            move |ok| Message::Toast(if ok { done.clone() } else { failed.clone() }),
        )
    }

    fn add_bookmark(&mut self) {
        let lang = self.lang;
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        let page = doc.page();
        if !doc.memory.bookmarks.iter().any(|(_, p)| *p == page) {
            let name = doc.opened.outline.iter().rfind(|h| h.page.is_some_and(|p| p <= page)).map_or_else(
                || fill(Key::BookmarkName.text(lang), &[("n", &(page + 1).to_string())]),
                |h| h.title.clone(),
            );
            doc.memory.bookmarks.push((name, page));
            doc.memory.bookmarks.sort_by_key(|(_, p)| *p);
        }
    }

    fn save_notes(&mut self, after: After, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        if doc.form_dirty() {
            return self.save_form(after, shell);
        }
        if !doc.editable() {
            shell.toast(self.t(if doc.opened.info.encrypted { Key::EncryptedSave } else { Key::NotesInCopy }));
            return Task::none();
        }
        let (path, notes, generation) = (doc.path.clone(), doc.notes.clone(), doc.generation);
        let failed = self.t(Key::SaveFailed).to_string();
        later(
            move || -> Result<(Vec<Note>, Vec<Note>), String> {
                write::save_notes(&path, &path, &notes).map_err(|error| match error {
                    WriteError::Io(reason) => reason,
                    _ => String::new(),
                })?;
                let written = crate::worker::Session::open(&path, None)
                    .map(|session| session.opened().notes.clone())
                    .map_err(|_| String::new())?;
                Ok((notes, written))
            },
            move |result| Message::Note(NoteMsg::Saved(generation, result.map_err(|_| failed.clone()), after.clone())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_export_to_markdown_grouped_by_page() {
        let note = |page, quote: &str, comment: &str, y| Note {
            id: 1,
            page,
            mark: Mark::Highlight,
            hue: Hue::Yellow,
            rects: vec![Rect::new(0.0, y, 1.0, 1.0)],
            quote: quote.into(),
            comment: comment.into(),
            author: String::new(),
            modified: String::new(),
            strokes: Vec::new(),
        };
        let notes = vec![note(6, "друга", "", 50.0), note(6, "перша", "Перевірити", 10.0), note(10, "інша", "", 0.0)];
        let labels: Vec<String> = (1..=12).map(|n| n.to_string()).collect();
        let text = markdown("Посібник", &notes, &labels);
        assert_eq!(text, "# Посібник\n\n## 7\n\n> перша\n\nПеревірити\n\n> друга\n\n\n## 11\n\n> інша\n\n");
    }

    #[test]
    fn web_searches_escape_the_query() {
        assert_eq!(
            search_url("робочі простори"),
            "https://duckduckgo.com/?q=%D1%80%D0%BE%D0%B1%D0%BE%D1%87%D1%96+%D0%BF%D1%80%D0%BE%D1%81%D1%82%D0%BE%D1%80%D0%B8"
        );
    }
}
