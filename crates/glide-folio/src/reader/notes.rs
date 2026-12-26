use super::{Doc, Selection, Tool};
use crate::doc::{Hue, Mark, Note, text};

impl Doc {
    #[must_use]
    pub fn dirty(&self) -> bool {
        self.notes != self.saved
    }

    #[must_use]
    pub fn drafting(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|(id, text)| self.notes.iter().any(|note| note.id == *id && note.comment != *text))
    }

    #[must_use]
    pub fn new_notes(&self) -> usize {
        self.notes.iter().filter(|n| !self.saved.iter().any(|s| s.id == n.id)).count()
    }

    pub fn remember(&mut self) {
        self.undo.push(self.notes.clone());
        if self.undo.len() > 64 {
            self.undo.remove(0);
        }
    }

    pub fn add_note(&mut self, note: Note) {
        self.remember();
        self.focus = Some(note.id);
        self.notes.push(note);
    }

    #[must_use]
    pub fn fresh_id(&self) -> u64 {
        let base = self.notes.iter().map(|n| n.id).max().unwrap_or(0);
        (base + 1).max(1 << 40)
    }

    #[must_use]
    pub fn note_from_selection(&self, mark: Mark, author: &str, now: &str) -> Option<Note> {
        let selection = self.selection.as_ref()?;
        let text = self.texts.get(&selection.page)?;
        let rects = text::line_rects(text, &selection.words);
        if rects.is_empty() {
            return None;
        }
        Some(Note {
            rects,
            quote: text::quote(text, &selection.words),
            ..self.blank_note(selection.page, mark, author, now)
        })
    }

    #[must_use]
    pub fn blank_note(&self, page: usize, mark: Mark, author: &str, now: &str) -> Note {
        Note {
            id: self.fresh_id(),
            page,
            mark,
            hue: self.hue,
            rects: Vec::new(),
            quote: String::new(),
            comment: String::new(),
            author: author.to_string(),
            modified: now.to_string(),
            strokes: Vec::new(),
        }
    }

    #[must_use]
    pub fn note_at(&self, page: usize, x: f32, y: f32) -> Option<u64> {
        let pin = 22.0 / self.zoom().max(0.01);
        let hit = self.notes.iter().rev().find(|n| {
            n.page == page
                && (n.rects.iter().any(|r| r.contains(x, y))
                    || (n.mark == Mark::Comment
                        && n.rects.first().is_some_and(|r| x >= r.x && x <= r.x + pin && y >= r.y && y <= r.y + pin)))
        });
        hit.map(|n| n.id)
    }

    pub fn select_words(&mut self, page: usize, words: Vec<usize>, author: &str, now: &str) {
        self.selection = Some(Selection { page, words });
        self.focus = None;
        if let Some(mark) = self.tool.and_then(Tool::mark)
            && let Some(note) = self.note_from_selection(mark, author, now)
        {
            self.add_note(note);
            self.selection = None;
        }
    }

    pub fn remove_note(&mut self, id: u64) {
        self.remember();
        self.notes.retain(|n| n.id != id);
        self.focus = None;
        self.draft = None;
    }

    pub fn recolour(&mut self, hue: Hue) {
        self.hue = hue;
        if let Some(id) = self.focus {
            self.remember();
            if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
                note.hue = hue;
            }
        }
    }

    pub fn save_draft(&mut self, now: String) {
        let Some((id, text)) = self.draft.take() else {
            return;
        };
        let edits = self.notes.iter().find(|n| n.id == id).is_some_and(|n| n.comment != text);
        let fresh = self.notes.iter().find(|n| n.id == id).is_some_and(|n| n.comment.is_empty())
            && self.undo.last().is_some_and(|before| !before.iter().any(|n| n.id == id));
        if edits && !fresh {
            self.remember();
        }
        if let Some(note) = self.notes.iter_mut().find(|n| n.id == id) {
            note.comment = text;
            note.modified = now;
        }
    }

    pub fn cancel_draft(&mut self) {
        if let Some((id, _)) = self.draft.take() {
            let empty = self
                .notes
                .iter()
                .any(|n| n.id == id && n.comment.is_empty() && matches!(n.mark, Mark::Comment | Mark::Text));
            if empty {
                self.notes.retain(|n| n.id != id);
            }
        }
    }
}
