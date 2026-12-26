use std::path::{Path, PathBuf};

use glide_sdk::Shell;
use glide_sdk::chooser::{Ask, Purpose};
use iced::Task;
use iced::widget::image::Handle;

use super::{App, Message, choose, later, save_dialog};
use crate::doc::write::{self, PageSource};
use crate::doc::{name_of, stem_of};
use crate::i18n::{Key, fill};
use crate::reader::{OrgPage, Organizer};

#[derive(Debug, Clone)]
pub enum Org {
    Start,
    Exit,
    Pick(usize),
    Rotate(i64),
    Remove,
    Clear,
    Reset,
    Insert,
    Chosen(PathBuf),
    Inserted(u64, Option<(PathBuf, Vec<Option<Handle>>)>),
    Scrolled(f32),
    Save,
    Extract,
    Target(bool, PathBuf),
    Done(Result<PathBuf, String>),
}

fn insertable(path: &Path) -> Option<(PathBuf, Vec<Option<Handle>>)> {
    if crate::doc::Format::of(path) != Some(crate::doc::Format::Pdf) {
        return None;
    }
    let mut session = crate::worker::Session::open(path, None).ok()?;
    if session.opened().info.encrypted {
        return None;
    }
    let widths: Vec<f32> = session.opened().pages.iter().map(|size| size.w).collect();
    let thumbs = widths
        .iter()
        .enumerate()
        .map(|(page, width)| {
            session.render(page, crate::reader::THUMB_SCALE_WIDTH / width.max(1.0)).map(|image| {
                let (w, h) = image.dimensions();
                Handle::from_rgba(w, h, image.into_raw())
            })
        })
        .collect();
    Some((path.to_path_buf(), thumbs))
}

impl App {
    pub fn org(&mut self, message: Org, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        match message {
            Org::Start => {
                doc.organizer = Some(Organizer::new(doc.count()));
                doc.find = None;
                return self.request_thumbs();
            }
            Org::Exit => {
                doc.organizer = None;
                return self.return_to_page();
            }
            Org::Pick(index) => {
                let (range, toggle) = (self.modifiers.shift(), self.modifiers.control());
                if let Some(org) = doc.organizer.as_mut() {
                    org.pick(index, range, toggle);
                }
            }
            Org::Rotate(by) => {
                if let Some(org) = doc.organizer.as_mut() {
                    org.rotate(by);
                }
            }
            Org::Remove => {
                if let Some(org) = doc.organizer.as_mut() {
                    org.remove();
                }
            }
            Org::Clear => {
                if let Some(org) = doc.organizer.as_mut() {
                    org.selected.clear();
                }
            }
            Org::Reset => {
                let first = doc.organizer.as_ref().map_or(0, |org| org.first);
                doc.organizer = Some(Organizer { first, ..Organizer::new(doc.count()) });
            }
            Org::Scrolled(fraction) => {
                if let Some(org) = doc.organizer.as_mut() {
                    org.first = (fraction.clamp(0.0, 1.0) * doc.opened.pages.len() as f32) as usize;
                }
                return self.request_thumbs();
            }
            Org::Insert => return self.insert_file(),
            Org::Chosen(_) => {}
            Org::Inserted(generation, found) => self.inserted(generation, found, shell),
            Org::Save | Org::Extract => return self.save_pages(matches!(message, Org::Extract)),
            Org::Target(extract, target) => return self.write_pages(extract, target),
            Org::Done(result) => self.pages_saved(result, shell),
        }
        Task::none()
    }

    fn insert_file(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let generation = doc.generation;
        choose(
            Ask {
                purpose: Purpose::Open,
                title: self.t(Key::InsertFromFile).trim_end_matches('…').into(),
                accept: self.t(Key::Open).into(),
                name: None,
                folder: doc.path.parent().map(Path::to_path_buf),
            },
            |path| Message::Org(Org::Chosen(path)),
        )
        .then(move |message| match message {
            Message::Org(Org::Chosen(path)) => {
                later(move || insertable(&path), move |found| Message::Org(Org::Inserted(generation, found)))
            }
            _ => Task::none(),
        })
    }

    fn inserted(&mut self, generation: u64, found: Option<(PathBuf, Vec<Option<Handle>>)>, shell: &mut Shell<Message>) {
        let Some(doc) = self.doc.as_mut() else {
            return;
        };
        if doc.generation != generation {
            return;
        }
        let Some((path, thumbs)) = found else {
            shell.toast(self.t(Key::Unsupported));
            return;
        };
        if let Some(org) = doc.organizer.as_mut() {
            let at = org.selected.iter().next_back().map_or(org.pages.len(), |last| last + 1);
            let count = thumbs.len();
            for (page, thumb) in thumbs.into_iter().enumerate().rev() {
                if let Some(thumb) = thumb {
                    org.extra.insert((path.clone(), page), thumb);
                }
                org.pages
                    .insert(at, OrgPage { source: PageSource::Other(path.clone(), page), rotate: 0, removed: false });
            }
            org.selected = (at..at + count).collect();
            org.anchor = Some(at);
        }
    }

    fn save_pages(&self, extract: bool) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let stem = stem_of(&doc.path);
        let name = format!(
            "{stem} ({}).pdf",
            if extract {
                self.t(Key::Pages).to_lowercase()
            } else {
                self.t(Key::SaveCopy).trim_end_matches('…').to_lowercase()
            }
        );
        save_dialog(
            self.t(Key::SaveCopy).trim_end_matches('…'),
            self.t(Key::Save),
            name,
            doc.path.parent().map(Path::to_path_buf),
            move |path| Message::Org(Org::Target(extract, path)),
        )
    }

    fn write_pages(&self, extract: bool, target: PathBuf) -> Task<Message> {
        let Some((doc, org)) = self.doc.as_ref().and_then(|doc| doc.organizer.as_ref().map(|org| (doc, org))) else {
            return Task::none();
        };
        let ops = org.ops(extract);
        let source = doc.path.clone();
        later(
            move || write::organize(&source, &ops, &target).map(|()| target.clone()).map_err(|e| format!("{e:?}")),
            |result| Message::Org(Org::Done(result)),
        )
    }

    fn pages_saved(&self, result: Result<PathBuf, String>, shell: &mut Shell<Message>) {
        match result {
            Ok(path) => {
                let name = name_of(&path);
                shell.toast_with(
                    fill(self.t(Key::SavedCopy), &[("name", &name)]),
                    self.t(Key::Open),
                    Message::OpenPath(path),
                );
            }
            Err(_) => shell.toast(self.t(Key::SaveFailed)),
        }
    }
}
