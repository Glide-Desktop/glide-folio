use iced::Task;

use super::{App, Message, later};
use crate::doc::{PageText, text};
use crate::reader::{Find, Scope};

const FIND_CHUNK: usize = 6;

#[derive(Debug, Clone)]
pub enum FindMsg {
    Open,
    Query(String),
    Next,
    Previous,
    Case(bool),
    Whole(bool),
    Scope(Scope),
    Close,
    Chunk(u64, usize, Vec<(usize, PageText)>),
    Pick(usize),
    Scrolled(f32, f32),
}

impl App {
    pub fn find(&mut self, message: FindMsg) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        match message {
            FindMsg::Open => {
                let find = doc.find.get_or_insert_with(Find::new);
                let resumed = !std::mem::replace(&mut find.open, true)
                    && find.query.trim().chars().count() >= 2
                    && find.scanned < doc.opened.pages.len();
                let (generation, scanned) = (find.generation, find.scanned);
                if let Some(selection) = &doc.selection
                    && let Some(text) = doc.texts.get(&selection.page)
                {
                    find.query = text::quote(text, &selection.words);
                    return Task::batch([self.restart_find(), iced::widget::operation::focus(crate::view::FIND_ID)]);
                }
                let more = if resumed { self.continue_find(generation, scanned) } else { Task::none() };
                Task::batch([more, iced::widget::operation::focus(crate::view::FIND_ID)])
            }
            FindMsg::Query(query) => {
                doc.find.get_or_insert_with(Find::new).query = query;
                self.restart_find()
            }
            FindMsg::Case(on) => {
                doc.find.get_or_insert_with(Find::new).case = on;
                self.restart_find()
            }
            FindMsg::Whole(on) => {
                doc.find.get_or_insert_with(Find::new).whole = on;
                self.restart_find()
            }
            FindMsg::Scope(scope) => {
                doc.find.get_or_insert_with(Find::new).scope = scope;
                self.restart_find()
            }
            FindMsg::Close => {
                if let Some(find) = doc.find.as_mut() {
                    find.open = false;
                    find.generation += 1;
                }
                Task::none()
            }
            FindMsg::Next | FindMsg::Previous => {
                let Some(find) = doc.find.as_mut() else {
                    return Task::none();
                };
                if find.hits.is_empty() {
                    return Task::none();
                }
                let len = find.hits.len();
                find.current = if matches!(message, FindMsg::Next) {
                    (find.current + 1) % len
                } else {
                    (find.current + len - 1) % len
                };
                let page = find.hits[find.current].page;
                self.jump(page, false)
            }
            FindMsg::Pick(index) => {
                let Some(find) = doc.find.as_mut() else {
                    return Task::none();
                };
                find.current = index;
                find.open = true;
                let page = find.hits.get(index).map_or(0, |h| h.page);
                self.jump(page, false)
            }
            FindMsg::Chunk(generation, next, pages) => {
                let Some(find) = doc.find.as_mut().filter(|f| f.generation == generation) else {
                    return Task::none();
                };
                for (page, text) in pages {
                    doc.texts.entry(page).or_insert(text);
                }
                let fresh = find.hits.is_empty();
                for page in find.scanned..next {
                    if let Some(text) = doc.texts.get(&page) {
                        let hits = text::find(page, text, &find.query, find.whole, find.case);
                        find.add(page, hits, &doc.opened.outline);
                    }
                }
                find.scanned = next;
                let first_hit_page = find.hits.first().filter(|_| fresh).map(|hit| hit.page);
                let more = self.continue_find(generation, next);
                let jump = first_hit_page.map_or_else(Task::none, |page| self.jump(page, false));
                Task::batch([more, jump])
            }
            FindMsg::Scrolled(offset, tall) => {
                if let Some(find) = doc.find.as_mut() {
                    find.scroll = offset;
                    find.tall = tall;
                }
                Task::none()
            }
        }
    }

    fn restart_find(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        let count = doc.count();
        let Some(find) = doc.find.as_mut() else {
            return Task::none();
        };
        find.generation += 1;
        find.clear();
        if find.query.trim().chars().count() < 2 {
            return Task::none();
        }
        if find.scope == Scope::Notes {
            for note in &doc.notes {
                let hay = format!("{} {}", note.quote, note.comment);
                if text::mentions(&hay, &find.query, find.whole, find.case) {
                    let hit = text::Hit {
                        page: note.page,
                        rects: note.rects.clone(),
                        before: String::new(),
                        matched: hay,
                        after: String::new(),
                    };
                    find.add(note.page, [hit], &doc.opened.outline);
                }
            }
            find.scanned = count;
            return Task::none();
        }
        let generation = find.generation;
        self.continue_find(generation, 0)
    }

    fn continue_find(&mut self, generation: u64, from: usize) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        if from >= doc.count() {
            return Task::none();
        }
        let to = (from + FIND_CHUNK).min(doc.count());
        let unread: Vec<usize> = (from..to).filter(|page| !doc.texts.contains_key(page)).collect();
        let session = doc.index.clone();
        later(
            move || {
                if unread.is_empty() {
                    return Vec::new();
                }
                let Ok(mut session) = session.lock() else {
                    return Vec::new();
                };
                unread.into_iter().map(|page| (page, session.text(page))).collect()
            },
            move |pages| Message::Find(FindMsg::Chunk(generation, to, pages)),
        )
    }
}
