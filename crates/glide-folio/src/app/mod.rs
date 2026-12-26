mod find;
mod form;
mod keys;
mod library;
mod menus;
mod notes;
mod ocr;
mod organize;
mod reading;
mod show;
mod tiles;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use glide_sdk::chooser::{self, Ask, Chosen, Purpose};
use glide_sdk::window::{Action, Window};
use glide_sdk::{Lang, Menu, Paint, Shell};
use iced::widget::image::Handle;
use iced::{Subscription, Task, keyboard};

pub use self::find::FindMsg;
pub use self::form::Form;
pub use self::library::{Chip, Lib, Place};
pub use self::notes::NoteMsg;
pub use self::organize::Org;
pub use self::reading::{Read, Skip};
pub use self::show::{PropsTab, Show};
use crate::doc::write::civil;
use crate::doc::{Hue, OpenError};
use crate::i18n::Key;
use crate::reader::Doc;
use crate::store::{self, Entry, Memory, Prefs};
use crate::worker::Session;

pub struct Slot<T>(pub Arc<Mutex<Option<T>>>);

impl<T> Slot<T> {
    pub fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(Some(value))))
    }

    #[must_use]
    pub fn take(&self) -> Option<T> {
        self.0.lock().ok().and_then(|mut slot| slot.take())
    }
}

impl<T> Clone for Slot<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> std::fmt::Debug for Slot<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Slot")
    }
}

pub type Sessions = Result<(Session, Session, u64), OpenError>;

#[derive(Debug, Clone)]
pub enum Screen {
    Library,
    Loading(PathBuf),
    Locked { path: PathBuf, text: String, wrong: bool, tries: u32, reveal: bool },
    Failed { path: PathBuf, error: OpenError },
    Reading,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum After {
    Stay,
    Quit,
    Library,
    Open(PathBuf),
}

#[derive(Debug, Clone)]
pub enum Message {
    Window(Action),
    Close,
    Copy(String),
    Ignore,
    Tick,
    Remember,
    Frame(Instant),
    ScaleFactor(f32),
    Library(Lib),
    OpenPath(PathBuf),
    Opened(u64, PathBuf, Slot<Sessions>),
    Read(Read),
    Find(FindMsg),
    Note(NoteMsg),
    Org(Org),
    Form(Form),
    Show(Show),
    Toast(String),
}

pub struct App {
    pub lang: Lang,
    pub paint: Paint,
    pub window: Window,
    pub screen: Screen,
    pub prefs: Prefs,
    pub memories: BTreeMap<String, Memory>,
    pub entries: Vec<Entry>,
    pub covers: BTreeMap<PathBuf, Option<Handle>>,
    pub covers_pending: Vec<PathBuf>,
    pub covering: bool,
    pub place: Place,
    pub chip: Chip,
    pub query: String,
    pub doc: Option<Doc>,
    pub generation: u64,
    pub scans: u64,
    pub password: Option<String>,
    pub props: Option<PropsTab>,
    pub page_input: Option<String>,
    pub modifiers: keyboard::Modifiers,
    pub dpr: f32,
    pub saved_memory: Option<(String, Memory)>,
    pub now: Instant,
    pub commented: bool,
}

pub async fn work<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (sender, receiver) = iced::futures::channel::oneshot::channel();
    let spawned = std::thread::Builder::new().name("glide-folio-work".into()).spawn(move || {
        let _ = sender.send(job());
    });
    drop(spawned);
    receiver.await.ok()
}

pub fn later<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static, done: impl Fn(T) -> Message + Send + 'static,
) -> Task<Message> {
    Task::perform(work(job), move |result| result.map_or(Message::Ignore, &done))
}

fn choose(ask: Ask, done: impl Fn(PathBuf) -> Message + Send + 'static) -> Task<Message> {
    let receiver = chooser::spawn(ask);
    Task::perform(async move { receiver.await.ok() }, move |chosen| match chosen {
        Some(Chosen::Paths(paths)) => paths.into_iter().next().map_or(Message::Ignore, &done),
        _ => Message::Ignore,
    })
}

fn save_dialog(
    title: &str, accept: &str, name: String, folder: Option<PathBuf>,
    done: impl Fn(PathBuf) -> Message + Send + 'static,
) -> Task<Message> {
    choose(Ask { purpose: Purpose::Save, title: title.into(), accept: accept.into(), name: Some(name), folder }, done)
}

#[must_use]
pub fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[must_use]
pub fn iso_date(unix: u64) -> String {
    let (year, month, day) = civil((unix / 86_400) as i64);
    format!("{year:04}-{month:02}-{day:02}")
}

#[must_use]
pub fn iso_now() -> String {
    glide_config::local_time().map_or_else(String::new, |t| {
        format!("{:04}-{:02}-{:02}T{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute)
    })
}

impl App {
    #[must_use]
    pub fn new(shell: &Shell<Message>) -> Self {
        Self {
            lang: shell.lang(),
            paint: *shell.paint(),
            window: *shell.window(),
            screen: Screen::Library,
            prefs: store::load_prefs(),
            memories: store::load_memories(),
            entries: Vec::new(),
            covers: BTreeMap::new(),
            covers_pending: Vec::new(),
            covering: false,
            place: Place::Recent,
            chip: Chip::All,
            query: String::new(),
            doc: None,
            generation: 0,
            scans: 0,
            password: None,
            props: None,
            page_input: None,
            modifiers: keyboard::Modifiers::default(),
            dpr: 1.0,
            saved_memory: None,
            now: Instant::now(),
            commented: false,
        }
    }

    #[must_use]
    pub fn t(&self, key: Key) -> &'static str {
        key.text(self.lang)
    }

    pub fn update(&mut self, message: Message, shell: &mut Shell<Message>) -> Task<Message> {
        match message {
            Message::Window(action) => {
                shell.window_action(action);
                Task::none()
            }
            Message::Close => self.leave(After::Quit, shell),
            Message::Copy(text) => {
                shell.toast(self.t(Key::Copied));
                iced::clipboard::write(text)
            }
            Message::Ignore => Task::none(),
            Message::Tick => {
                self.expire_chip();
                Task::none()
            }
            Message::Remember => {
                self.note_doc(false);
                Task::none()
            }
            Message::Frame(now) => {
                self.now = now;
                Task::none()
            }
            Message::ScaleFactor(factor) => {
                self.dpr = factor.max(1.0);
                if let Some(doc) = self.doc.as_mut() {
                    doc.dpr = self.dpr;
                }
                self.request_visible()
            }
            Message::Library(lib) => self.library(lib, shell),
            Message::OpenPath(path) => self.leave(After::Open(path), shell),
            Message::Opened(generation, path, slot) => self.opened(generation, path, &slot),
            Message::Read(read) => self.read(read, shell),
            Message::Find(find) => self.find(find),
            Message::Note(note) => self.note(note, shell),
            Message::Org(org) => self.org(org, shell),
            Message::Form(form) => self.form(form, shell),
            Message::Show(show) => self.show(show, shell),
            Message::Toast(text) => {
                shell.toast(text);
                Task::none()
            }
        }
    }

    pub fn leave(&mut self, after: After, shell: &mut Shell<Message>) -> Task<Message> {
        if let Some(doc) = &self.doc
            && (doc.dirty() || doc.form_dirty() || doc.drafting())
        {
            let mut dialog = glide_sdk::Dialog::new(
                crate::i18n::fill(self.t(Key::UnsavedTitle), &[("name", &doc.name)]),
                self.t(Key::UnsavedBody),
            )
            .choice(self.t(Key::DontSave), glide_sdk::Tone::Danger, Message::Note(NoteMsg::Discard(after.clone())))
            .cancel(self.t(Key::Cancel));
            if doc.editable() {
                dialog =
                    dialog.choice(self.t(Key::Save), glide_sdk::Tone::Accent, Message::Note(NoteMsg::SaveThen(after)));
            }
            shell.dialog(dialog);
            return Task::none();
        }
        self.proceed(after, shell)
    }

    pub fn proceed(&mut self, after: After, shell: &mut Shell<Message>) -> Task<Message> {
        match after {
            After::Stay => Task::none(),
            After::Quit => {
                self.remember_doc();
                // join: a detached save thread dies with the process
                let _ = store::save_memories_later(store::trimmed(&self.memories)).join();
                shell.exit();
                Task::none()
            }
            After::Library => {
                self.remember_doc();
                self.doc = None;
                self.screen = Screen::Library;
                self.rescan()
            }
            After::Open(path) => self.load(path, None),
        }
    }

    pub fn remember_doc(&mut self) {
        self.note_doc(true);
    }

    fn current_memory(&self) -> Option<(String, Memory)> {
        let doc = self.doc.as_ref()?;
        let mut memory = doc.lasting_memory();
        memory.notes = doc.notes.len();
        memory.unsigned = doc.opened.fields.iter().enumerate().any(|(index, f)| {
            matches!(f.kind, crate::doc::FieldKind::Signature { signed: false, stamped: false, .. })
                && !doc.stamped(index)
        });
        memory.filled = doc.filled();
        Some((store::key(&doc.path), memory))
    }

    fn position_unsaved(&self) -> bool {
        self.current_memory().is_some_and(|(key, memory)| {
            self.saved_memory
                .as_ref()
                .is_none_or(|(known, saved)| *known != key || Memory { opened: saved.opened, ..memory } != *saved)
        })
    }

    fn note_doc(&mut self, eager: bool) {
        let unsaved = self.position_unsaved();
        let Some((key, mut memory)) = self.current_memory() else {
            return;
        };
        memory.opened = unix_now();
        let unchanged =
            !unsaved && (!eager || self.saved_memory.as_ref().is_some_and(|(_, saved)| saved.opened == memory.opened));
        self.memories.insert(key.clone(), memory.clone());
        if !unchanged {
            self.saved_memory = Some((key, memory));
            drop(store::save_memories_later(self.memories.clone()));
        }
    }

    fn expire_chip(&mut self) {
        if let Some(doc) = self.doc.as_mut()
            && let Some((_, since)) = doc.back_chip
            && since.elapsed() > Duration::from_secs(8)
        {
            doc.back_chip = None;
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let mut subs = vec![iced::event::listen_with(|event, _, _| match event {
            iced::Event::Window(iced::window::Event::Rescaled(factor)) => Some(Message::ScaleFactor(factor)),
            _ => None,
        })];
        if self.doc.as_ref().is_some_and(|doc| doc.back_chip.is_some()) {
            subs.push(iced::time::every(Duration::from_secs(2)).map(|_| Message::Tick));
        }
        if self.position_unsaved() {
            subs.push(iced::time::every(Duration::from_secs(10)).map(|_| Message::Remember));
        }
        if self.doc.as_ref().and_then(|doc| doc.present.as_ref()).is_some_and(|present| present.chrome(self.now)) {
            subs.push(iced::time::every(Duration::from_millis(500)).map(|_| Message::Frame(Instant::now())));
        }
        Subscription::batch(subs)
    }

    #[must_use]
    pub fn hue_name(&self, hue: Hue) -> &'static str {
        self.t(match hue {
            Hue::Yellow => Key::Yellow,
            Hue::Green => Key::Green,
            Hue::Blue => Key::Blue,
            Hue::Red => Key::Red,
            Hue::Purple => Key::Purple,
        })
    }

    #[must_use]
    pub fn subtitle(&self) -> String {
        match &self.doc {
            Some(doc) if matches!(self.screen, Screen::Reading) => doc.name.clone(),
            _ => String::new(),
        }
    }
}

impl glide_sdk::App for App {
    type Message = Message;

    fn new(shell: &mut Shell<Message>) -> (Self, Task<Message>) {
        let mut app = Self::new(shell);
        let scan = app.rescan();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let open = app.reopened(&args, shell);
        let scale = iced::window::latest().and_then(iced::window::scale_factor).map(Message::ScaleFactor);
        (app, Task::batch([scan, open, scale]))
    }

    fn title(&self, _: &Shell<Message>) -> String {
        match (&self.doc, &self.screen) {
            (Some(doc), Screen::Reading) => format!("{} — {}", doc.name, self.t(Key::AppName)),
            _ => self.t(Key::AppName).to_string(),
        }
    }

    fn update(&mut self, message: Message, shell: &mut Shell<Message>) -> Task<Message> {
        Self::update(self, message, shell)
    }

    fn view<'a>(&'a self, _: &'a Shell<Message>) -> iced::Element<'a, Message> {
        crate::view::view(self)
    }

    fn subscription(&self) -> Subscription<Message> {
        Self::subscription(self)
    }

    fn menus(&self, _: &Shell<Message>) -> Vec<Menu<Message>> {
        Self::menus(self)
    }

    fn window_changed(&mut self, shell: &mut Shell<Message>) -> Task<Message> {
        self.window = *shell.window();
        self.fit_viewport()
    }

    fn key(&mut self, event: &keyboard::Event, captured: bool, shell: &mut Shell<Message>) -> Task<Message> {
        Self::key(self, event, captured, shell)
    }

    fn paint(&self, _: &Shell<Message>) -> Paint {
        self.paint
    }

    fn look_changed(&mut self, shell: &mut Shell<Message>) -> Task<Message> {
        self.lang = shell.lang();
        self.paint = *shell.paint();
        Task::none()
    }

    fn close_requested(&mut self, shell: &mut Shell<Message>) -> Task<Message> {
        self.leave(After::Quit, shell)
    }

    fn reopened(&mut self, args: Vec<String>, shell: &mut Shell<Message>) -> Task<Message> {
        Self::reopened(self, &args, shell)
    }
}
