use iced::Task;
use iced::widget::image::Handle;

use super::{App, Message, Read, later};
use crate::reader::{STEPS, THUMB_SCALE_WIDTH, tint};
use crate::store::Paper;
use crate::worker::Session;

#[must_use]
pub fn rendered_scale(session: &Session, page: usize, width: u32, asked: f32) -> f32 {
    session.opened().pages.get(page).filter(|size| size.w > 0.0).map_or(asked, |size| width as f32 / size.w)
}

impl App {
    pub fn request_visible(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if doc.reflow() {
            return Task::none();
        }
        let mut tasks = Vec::new();
        for key in doc.missing_tiles() {
            doc.pending.insert(key);
            let session = doc.raster.clone();
            let generation = doc.generation;
            let keep = doc.memory.keep_images;
            tasks.push(later(
                move || {
                    let mut session = session.lock().ok()?;
                    let (page, step, paper) = key;
                    let scale = STEPS[step];
                    let images = if paper != Paper::White && keep { session.text(page).images } else { Vec::new() };
                    let mut image = session.render(page, scale)?;
                    let scale = rendered_scale(&session, page, image.width(), scale);
                    let keep: Vec<(u32, u32, u32, u32)> = images
                        .iter()
                        .map(|r| {
                            (
                                (r.x * scale) as u32,
                                (r.y * scale) as u32,
                                (r.w * scale).ceil() as u32,
                                (r.h * scale).ceil() as u32,
                            )
                        })
                        .collect();
                    tint(&mut image, paper, &keep);
                    let (w, h) = image.dimensions();
                    Some(Handle::from_rgba(w, h, image.into_raw()))
                },
                move |handle| Message::Read(Read::Tile(generation, keep, key, handle)),
            ));
        }
        for page in doc.visible() {
            if doc.texts.contains_key(&page) || !doc.texts_pending.insert(page) {
                continue;
            }
            let session = doc.index.clone();
            let generation = doc.generation;
            tasks.push(later(
                move || {
                    let mut session = session.lock().ok()?;
                    Some((session.text(page), session.links(page)))
                },
                move |found| match found {
                    Some((text, links)) => Message::Read(Read::Text(generation, page, text, links)),
                    None => Message::Ignore,
                },
            ));
        }
        Task::batch(tasks)
    }

    pub fn request_thumbs(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let around = doc.page();
        self.thumbs_range(around.saturating_sub(4), around + 10)
    }

    pub fn thumbs_range(&mut self, from: usize, to: usize) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if doc.reflow() {
            return Task::none();
        }
        let mut tasks = Vec::new();
        for page in from..to.min(doc.count()) {
            if doc.thumbs.contains_key(&page) || !doc.thumbs_pending.insert(page) {
                continue;
            }
            let session = doc.index.clone();
            let generation = doc.generation;
            let width = doc.size(page).w;
            tasks.push(later(
                move || {
                    let mut session = session.lock().ok()?;
                    let image = session.render(page, THUMB_SCALE_WIDTH / width.max(1.0))?;
                    let (w, h) = image.dimensions();
                    Some(Handle::from_rgba(w, h, image.into_raw()))
                },
                move |handle| Message::Read(Read::Thumb(generation, page, handle)),
            ));
        }
        Task::batch(tasks)
    }
}
