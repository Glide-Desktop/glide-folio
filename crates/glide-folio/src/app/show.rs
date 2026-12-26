use std::path::{Path, PathBuf};
use std::time::Instant;

use glide_sdk::Shell;
use glide_sdk::window::Action;
use iced::Task;

use super::{App, Message, Org, Read, later, save_dialog};
use crate::doc::write::{self, Signature};
use crate::doc::{Format, Note, PageText, convert, name_of, stem_of};
use crate::i18n::{Key, fill};
use crate::reader::{Ocr, Organizer, Present};
use crate::store::{Layout, Zoom};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropsTab {
    General,
    Fonts,
    Security,
}

#[derive(Debug, Clone)]
pub enum Show {
    Present,
    Slide(i32),
    Pause,
    Exit,
    Bare(bool),
    Properties(bool),
    Tab(PropsTab),
    Print,
    Printed(bool),
    SaveCopy,
    CopyTarget(PathBuf),
    Reveal,
    OpenWith,
    Shortcuts,
    More,
    ZoomMenu,
    Ocr,
    OcrPage(u64, usize, Option<PageText>),
    OcrReady(u64, PathBuf, Option<String>),
    OcrDismiss,
    Recover,
    Moved,
}

fn copy_with_notes(source: &Path, target: &Path, notes: Option<&[Note]>) -> bool {
    if let Some(notes) = notes {
        return write::save_notes(source, target, notes).is_ok();
    }
    let same = std::fs::canonicalize(source).ok().zip(std::fs::canonicalize(target).ok()).is_some_and(|(a, b)| a == b);
    same || std::fs::copy(source, target).is_ok()
}

fn print_document(
    source: PathBuf, format: Format, converted: bool, title: &str, values: &[(String, String)],
    signatures: &[Signature], notes: Option<&[Note]>,
) -> bool {
    let pdf = if converted { convert::to_pdf(&source, format).ok() } else { Some(source) };
    let Some(pdf) = pdf else {
        return false;
    };
    if notes.is_none() && values.is_empty() && signatures.is_empty() {
        return crate::print::print(&pdf, title);
    }
    let private = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .unwrap_or_else(convert::cache_dir);
    let _ = std::fs::create_dir_all(&private);
    let copy = convert::scratch(&private.join("glide-folio-print.pdf"));
    let ok = write::fill(&pdf, values, signatures, notes, &copy).is_ok() && crate::print::print(&copy, title);
    let _ = std::fs::remove_file(&copy);
    ok
}

impl App {
    pub fn show(&mut self, message: Show, shell: &mut Shell<Message>) -> Task<Message> {
        match message {
            Show::Present => self.present(shell),
            Show::Slide(by) => self.read(Read::Step(by), shell),
            Show::Pause => {
                self.pause();
                Task::none()
            }
            Show::Exit => {
                if let Some(doc) = self.doc.as_mut()
                    && doc.present.take().is_some()
                {
                    doc.leave_full_screen_mode();
                    if !doc.bare {
                        shell.window_action(Action::ToggleFullscreen);
                    }
                }
                self.return_to_page()
            }
            Show::Bare(on) => self.bare(on, shell),
            Show::Properties(open) => {
                self.props = open.then_some(PropsTab::General);
                Task::none()
            }
            Show::Tab(tab) => {
                self.props = Some(tab);
                Task::none()
            }
            Show::Print => self.print(shell),
            Show::Printed(ok) => {
                if !ok {
                    shell.toast(self.t(Key::PrintFailed));
                }
                Task::none()
            }
            Show::SaveCopy => self.choose_copy(),
            Show::CopyTarget(target) => self.save_copy(target),
            Show::Reveal => {
                if let Some(doc) = self.doc.as_ref() {
                    let _ = glide_sdk::system::reveal(&doc.path, crate::APP_ID);
                }
                Task::none()
            }
            Show::OpenWith => {
                if let Some(doc) = self.doc.as_ref() {
                    let target = doc.opened.view_only.clone().unwrap_or_else(|| doc.path.clone());
                    let _ = glide_sdk::system::open(&target.to_string_lossy(), crate::APP_ID);
                }
                Task::none()
            }
            Show::Shortcuts => {
                self.show_shortcuts(shell);
                Task::none()
            }
            Show::More => {
                let items = self.more_menu();
                shell.context_menu(items);
                Task::none()
            }
            Show::ZoomMenu => {
                let items = self.zoom_menu();
                shell.context_menu(items);
                Task::none()
            }
            Show::Ocr => self.start_ocr(shell),
            Show::OcrPage(generation, page, text) => self.ocr_page_read(generation, page, text, shell),
            Show::OcrReady(generation, tool, langs) => self.ocr_ready(generation, tool, langs, shell),
            Show::OcrDismiss => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.ocr = Ocr::Hidden;
                }
                Task::none()
            }
            Show::Recover => self.recover(shell),
            Show::Moved => {
                if let Some(present) = self.doc.as_mut().and_then(|d| d.present.as_mut()) {
                    self.now = Instant::now();
                    present.moved = self.now;
                }
                Task::none()
            }
        }
    }

    fn present(&mut self, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if doc.present.is_some() {
            return Task::none();
        }
        let now = Instant::now();
        doc.present = Some(Present { started: now, paused: None, moved: now });
        doc.restore.get_or_insert((doc.memory.layout, doc.memory.zoom));
        doc.memory.zoom = Zoom::FitPage;
        doc.memory.layout = Layout::Single;
        if !doc.bare {
            shell.window_action(Action::ToggleFullscreen);
        }
        self.now = now;
        Task::batch([self.request_visible(), self.request_thumbs()])
    }

    fn pause(&mut self) {
        if let Some(present) = self.doc.as_mut().and_then(|d| d.present.as_mut()) {
            present.paused = match present.paused {
                Some(paused) => {
                    present.started += paused.elapsed();
                    None
                }
                None => Some(Instant::now()),
            };
        }
    }

    fn bare(&mut self, on: bool, shell: &mut Shell<Message>) -> Task<Message> {
        if let Some(doc) = self.doc.as_mut()
            && doc.bare != on
        {
            if doc.present.is_none() {
                shell.window_action(Action::ToggleFullscreen);
            }
            doc.bare = on;
            if on {
                doc.restore.get_or_insert((doc.memory.layout, doc.memory.zoom));
                doc.memory.zoom = Zoom::FitPage;
                doc.memory.layout = Layout::Single;
            } else {
                doc.leave_full_screen_mode();
            }
        }
        self.return_to_page()
    }

    fn print(&self, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let format = doc.opened.format;
        let converted = convert::tool_for(format).is_some();
        if format != Format::Pdf && !converted {
            shell.toast(self.t(Key::PrintUnsupported));
            return Task::none();
        }
        let source = doc.path.clone();
        let title = doc.name.clone();
        let writable = !doc.opened.info.encrypted;
        let notes = (writable && (doc.dirty() || converted && !doc.notes.is_empty())).then(|| doc.notes.clone());
        let values: Vec<(String, String)> = if writable && doc.form_dirty() && !converted {
            doc.values.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
        } else {
            Vec::new()
        };
        let signatures = if writable && !converted { self.pending_signatures() } else { Vec::new() };
        later(
            move || print_document(source, format, converted, &title, &values, &signatures, notes.as_deref()),
            |ok| Message::Show(Show::Printed(ok)),
        )
    }

    fn choose_copy(&self) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let name = if convert::tool_for(doc.opened.format).is_some() {
            let stem = stem_of(&doc.path);
            format!("{stem}.pdf")
        } else {
            doc.name.clone()
        };
        save_dialog(
            self.t(Key::SaveCopy).trim_end_matches('…'),
            self.t(Key::Save),
            name,
            doc.path.parent().map(Path::to_path_buf),
            |path| Message::Show(Show::CopyTarget(path)),
        )
    }

    fn save_copy(&self, target: PathBuf) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let (source, format) = (doc.path.clone(), doc.opened.format);
        let converted = convert::tool_for(format).is_some();
        let as_pdf = converted && target.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let writable = (format.annotates_in_place() || as_pdf) && !doc.opened.info.encrypted;
        let changed = if as_pdf { !doc.notes.is_empty() } else { doc.dirty() };
        let notes = (writable && changed).then(|| doc.notes.clone());
        let name = name_of(&target);
        let done = fill(self.t(Key::SavedCopy), &[("name", &name)]);
        let failed = self.t(Key::SaveFailed).to_string();
        later(
            move || {
                let source = if as_pdf {
                    match convert::to_pdf(&source, format) {
                        Ok(pdf) => pdf,
                        Err(_) => return false,
                    }
                } else {
                    source
                };
                copy_with_notes(&source, &target, notes.as_deref())
            },
            move |ok| Message::Toast(if ok { done.clone() } else { failed.clone() }),
        )
    }

    fn show_shortcuts(&self, shell: &mut Shell<Message>) {
        let rows = [
            ("Ctrl+F", Key::Find),
            ("F3", Key::NextMatch),
            ("Ctrl+D", Key::AddBookmark),
            ("F9", Key::SidePanel),
            ("F5", Key::Presentation),
            ("F11", Key::Fullscreen),
            ("Ctrl+= / Ctrl+-", Key::ZoomIn),
            ("Alt+←", Key::Back),
            ("Alt+Enter", Key::Properties),
        ];
        let body = rows.iter().map(|(keys, key)| format!("{keys} — {}", self.t(*key))).collect::<Vec<_>>().join("\n");
        shell.dialog(glide_sdk::Dialog::new(self.t(Key::Shortcuts), body).cancel(self.t(Key::Done)));
    }

    fn recover(&mut self, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let broken = doc.opened.broken.clone();
        let mut org = Organizer::new(doc.count());
        for page in broken {
            if let Some(entry) = org.pages.get_mut(page) {
                entry.removed = true;
            }
        }
        if let Some(doc) = self.doc.as_mut() {
            doc.organizer = Some(org);
        }
        self.org(Org::Save, shell)
    }
}
