use std::sync::{Arc, Mutex, Weak};

use iced::Task;
use iced::widget::image::Handle;

use super::{App, Message, Read, Skip, later};
use crate::reader::{STEPS, THUMB_SCALE_WIDTH, Wanted, tint};
use crate::store::Paper;
use crate::worker::Session;

#[must_use]
pub fn rendered_scale(session: &Session, page: usize, width: u32, asked: f32) -> f32 {
    session.opened().pages.get(page).filter(|size| size.w > 0.0).map_or(asked, |size| width as f32 / size.w)
}

fn skips(wanted: &Weak<Mutex<Wanted>>, keeps: impl FnOnce(&Wanted) -> bool) -> bool {
    wanted.upgrade().is_none_or(|wanted| wanted.lock().is_ok_and(|wanted| !keeps(&wanted)))
}

fn draw(session: &mut Session, key: (usize, usize, Paper), keep: bool) -> Option<Handle> {
    let (page, step, paper) = key;
    let scale = STEPS[step];
    let images = if paper != Paper::White && keep { session.text(page).images } else { Vec::new() };
    let mut image = session.render(page, scale)?;
    let scale = rendered_scale(session, page, image.width(), scale);
    let keep: Vec<(u32, u32, u32, u32)> = images
        .iter()
        .map(|r| ((r.x * scale) as u32, (r.y * scale) as u32, (r.w * scale).ceil() as u32, (r.h * scale).ceil() as u32))
        .collect();
    tint(&mut image, paper, &keep);
    let (w, h) = image.dimensions();
    Some(Handle::from_rgba(w, h, image.into_raw()))
}

impl App {
    pub fn request_visible(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if doc.reflow() {
            return Task::none();
        }
        let shown = doc.shown_tiles();
        let pages: Vec<usize> = shown.iter().map(|(page, _, _)| *page).collect();
        if let Ok(mut wanted) = doc.wanted.lock() {
            wanted.tiles.clone_from(&shown);
            wanted.texts.clone_from(&pages);
        }
        let mut tasks = Vec::new();
        for key in shown {
            if !doc.lacks(&key) {
                continue;
            }
            doc.pending.insert(key);
            let session = doc.raster.clone();
            let wanted = Arc::downgrade(&doc.wanted);
            let generation = doc.generation;
            let keep = doc.memory.keep_images;
            tasks.push(later(
                move || {
                    let Ok(mut session) = session.lock() else {
                        return Some(None);
                    };
                    (!skips(&wanted, |wanted| wanted.tiles.contains(&key))).then(|| draw(&mut session, key, keep))
                },
                move |drawn| {
                    Message::Read(match drawn {
                        Some(handle) => Read::Tile(generation, keep, key, handle),
                        None => Read::Skipped(generation, Skip::Tile(key)),
                    })
                },
            ));
        }
        for page in pages {
            if doc.texts.contains_key(&page) || !doc.texts_pending.insert(page) {
                continue;
            }
            let session = doc.index.clone();
            let wanted = Arc::downgrade(&doc.wanted);
            let generation = doc.generation;
            tasks.push(later(
                move || {
                    let mut session = session.lock().ok()?;
                    let skip = skips(&wanted, |wanted| wanted.texts.contains(&page));
                    Some((!skip).then(|| (session.text(page), session.links(page))))
                },
                move |found| match found {
                    Some(Some((text, links))) => Message::Read(Read::Text(generation, page, text, links)),
                    Some(None) => Message::Read(Read::Skipped(generation, Skip::Text(page))),
                    None => Message::Ignore,
                },
            ));
        }
        Task::batch(tasks)
    }

    pub fn request_thumbs(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if doc.reflow() {
            return Task::none();
        }
        let pages = doc.thumbs_on_screen();
        if let Ok(mut wanted) = doc.wanted.lock() {
            wanted.thumbs.clone_from(&pages);
        }
        let mut tasks = Vec::new();
        for page in pages {
            if doc.thumbs.contains_key(&page) || !doc.thumbs_pending.insert(page) {
                continue;
            }
            let session = doc.index.clone();
            let wanted = Arc::downgrade(&doc.wanted);
            let generation = doc.generation;
            let width = doc.size(page).w;
            tasks.push(later(
                move || {
                    let Ok(mut session) = session.lock() else {
                        return Some(None);
                    };
                    (!skips(&wanted, |wanted| wanted.thumbs.contains(&page))).then(|| {
                        let image = session.render(page, THUMB_SCALE_WIDTH / width.max(1.0))?;
                        let (w, h) = image.dimensions();
                        Some(Handle::from_rgba(w, h, image.into_raw()))
                    })
                },
                move |drawn| {
                    Message::Read(match drawn {
                        Some(handle) => Read::Thumb(generation, page, handle),
                        None => Read::Skipped(generation, Skip::Thumb(page)),
                    })
                },
            ));
        }
        Task::batch(tasks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_queued_job_is_skipped_when_its_page_is_gone_or_the_document_is_closed() {
        let wanted = Arc::new(Mutex::new(Wanted { texts: vec![3, 4], ..Wanted::default() }));
        let queued = Arc::downgrade(&wanted);
        assert!(!skips(&queued, |wanted| wanted.texts.contains(&4)));
        assert!(skips(&queued, |wanted| wanted.texts.contains(&5)));
        drop(wanted);
        assert!(skips(&queued, |_| true));
    }
}
