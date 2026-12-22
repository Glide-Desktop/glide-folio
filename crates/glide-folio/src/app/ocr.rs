use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use glide_sdk::Shell;
use iced::Task;

use super::tiles::rendered_scale;
use super::{App, Message, Show, later};
use crate::doc::PageText;
use crate::i18n::Key;
use crate::reader::Ocr;
use crate::worker::Session;

fn recognise(session: &Mutex<Session>, tool: &Path, langs: &str, page: usize) -> Option<PageText> {
    let (image, scale) = {
        let mut session = session.lock().ok()?;
        let image = session.render(page, 2.0)?;
        let scale = rendered_scale(&session, page, image.width(), 2.0);
        (image, scale)
    };
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).ok()?;
    let mut child = Command::new(tool)
        .args(["stdin", "stdout", "-l", langs, "tsv"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let fed = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(png.get_ref()).is_ok());
    let output = child.wait_with_output().ok()?;
    (fed && output.status.success()).then(|| crate::ocr::parse_tsv(&String::from_utf8_lossy(&output.stdout), scale))
}

fn ocr_page(session: Arc<Mutex<Session>>, tool: PathBuf, langs: String, generation: u64, page: usize) -> Task<Message> {
    later(
        move || recognise(&session, &tool, &langs, page),
        move |text| Message::Show(Show::OcrPage(generation, page, text)),
    )
}

impl App {
    pub(super) fn start_ocr(&mut self, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if matches!(doc.ocr, Ocr::Running { .. } | Ocr::Starting) || doc.count() == 0 {
            return Task::none();
        }
        let Some(tool) = crate::doc::convert::find(&["tesseract"]) else {
            shell.toast(self.t(Key::NoTesseract));
            return Task::none();
        };
        doc.ocr = Ocr::Starting;
        let generation = doc.generation;
        later(
            move || {
                let langs = crate::ocr::languages(&tool);
                (tool, langs)
            },
            move |(tool, langs)| Message::Show(Show::OcrReady(generation, tool, langs)),
        )
    }

    pub(super) fn ocr_ready(
        &mut self, generation: u64, tool: PathBuf, langs: Option<String>, shell: &mut Shell<Message>,
    ) -> Task<Message> {
        let Some(doc) = self.doc.as_mut().filter(|d| d.generation == generation && d.ocr == Ocr::Starting) else {
            return Task::none();
        };
        let Some(langs) = langs else {
            doc.ocr = Ocr::Offer;
            shell.toast(self.t(Key::NoOcrLanguage));
            return Task::none();
        };
        doc.ocr = Ocr::Running { done: 0, total: doc.count(), tool: tool.clone(), langs: langs.clone() };
        ocr_page(doc.index.clone(), tool, langs, generation, 0)
    }

    pub(super) fn ocr_page_read(
        &mut self, generation: u64, page: usize, text: Option<PageText>, shell: &mut Shell<Message>,
    ) -> Task<Message> {
        let Some(doc) = self.doc.as_mut().filter(|d| d.generation == generation) else {
            return Task::none();
        };
        if let Some(text) = text {
            doc.texts.insert(page, text);
        }
        let Ocr::Running { done, total, tool, langs } = &mut doc.ocr else {
            return Task::none();
        };
        *done += 1;
        if *done >= *total {
            doc.ocr = Ocr::Done;
            shell.toast(self.t(Key::Recognised));
            return Task::none();
        }
        let (next, tool, langs) = (*done, tool.clone(), langs.clone());
        ocr_page(doc.index.clone(), tool, langs, generation, next)
    }
}
