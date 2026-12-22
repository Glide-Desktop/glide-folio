use glide_sdk::Shell;
use iced::keyboard::key::Named;
use iced::{Task, keyboard};

use super::{App, FindMsg, Form, Message, NoteMsg, Org, Read, Show};
use crate::reader::Ocr;

impl App {
    pub fn key(&mut self, event: &keyboard::Event, captured: bool, shell: &mut Shell<Message>) -> Task<Message> {
        if let keyboard::Event::ModifiersChanged(modifiers) = event {
            self.modifiers = *modifiers;
            return Task::none();
        }
        let keyboard::Event::KeyPressed { key, modifiers, physical_key, .. } = event else {
            return Task::none();
        };
        if !captured
            && !shell.has_dialog()
            && let Some(message) = glide_sdk::menu::shortcut(&self.menus(), key, *physical_key, *modifiers)
        {
            return self.update(message, shell);
        }
        if captured || shell.has_dialog() {
            if matches!(key, keyboard::Key::Named(Named::Escape)) && self.doc.as_ref().is_some_and(|d| d.find.is_some())
            {
                return self.update(Message::Find(FindMsg::Close), shell);
            }
            return Task::none();
        }
        let reading = self.doc.is_some() && !modifiers.control() && !modifiers.alt() && !modifiers.logo();
        let mirrored = self.doc.as_ref().is_some_and(|d| d.memory.rtl);
        let step = |by: i32| Some(Message::Read(Read::Step(by)));
        let message = match key.as_ref() {
            keyboard::Key::Named(Named::Escape) => self.escape(),
            keyboard::Key::Named(Named::PageDown) if reading => Some(Message::Read(Read::Scroll(1))),
            keyboard::Key::Named(Named::PageUp) if reading => Some(Message::Read(Read::Scroll(-1))),
            keyboard::Key::Named(Named::ArrowRight) if reading => step(if mirrored { -1 } else { 1 }),
            keyboard::Key::Named(Named::ArrowLeft) if reading => step(if mirrored { 1 } else { -1 }),
            keyboard::Key::Named(Named::Space) if self.doc.as_ref().is_some_and(|d| d.present.is_some()) => {
                Some(Message::Show(Show::Slide(1)))
            }
            keyboard::Key::Named(Named::Home) if reading => Some(Message::Read(Read::Go(0))),
            keyboard::Key::Named(Named::End) if reading => Some(Message::Read(Read::Go(usize::MAX))),
            keyboard::Key::Named(Named::F3) if self.doc.is_some() => {
                Some(Message::Find(if modifiers.shift() { FindMsg::Previous } else { FindMsg::Next }))
            }
            _ => None,
        };
        message.map_or_else(Task::none, |message| self.update(message, shell))
    }

    fn escape(&self) -> Option<Message> {
        let doc = self.doc.as_ref()?;
        if doc.present.is_some() {
            return Some(Message::Show(Show::Exit));
        }
        if doc.bare {
            return Some(Message::Show(Show::Bare(false)));
        }
        if doc.signing.is_some() || doc.placing.is_some() {
            return Some(Message::Form(Form::SignCancel));
        }
        if doc.popover {
            return Some(Message::Read(Read::Popover(false)));
        }
        if doc.find.as_ref().is_some_and(|f| f.open) {
            return Some(Message::Find(FindMsg::Close));
        }
        if doc.organizer.is_some() {
            return Some(Message::Org(Org::Exit));
        }
        if doc.selection.is_some() || doc.focus.is_some() || doc.hover.is_some() {
            return Some(Message::Note(NoteMsg::Clear));
        }
        if doc.tool.is_some() {
            return Some(Message::Note(NoteMsg::Tool(None)));
        }
        if matches!(doc.ocr, Ocr::Running { .. } | Ocr::Starting) {
            return Some(Message::Show(Show::OcrDismiss));
        }
        None
    }
}
