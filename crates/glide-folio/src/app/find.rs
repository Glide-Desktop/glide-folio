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
}

impl App {
    pub fn find(&mut self, message: FindMsg) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        match message {
            FindMsg::Open => {
                let find = doc.find.get_or_insert_with(Find::new);
                find.open = true;
                if let Some(selection) = &doc.selection
                    && let Some(text) = doc.texts.get(&selection.page)
                {
                    find.query = text::quote(text, &selection.words);
                    return Task::batch([self.restart_find(), iced::widget::operation::focus(crate::view::FIND_ID)]);
                }
                iced::widget::operation::focus(crate::view::FIND_ID)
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
                    find.hits.extend(text::find(page, &text, &find.query, find.whole, find.case));
                    doc.texts.entry(page).or_insert(text);
                }
                find.scanned = next;
                let first_hit_page = (find.hits.len() == 1).then(|| find.hits[0].page);
                let more = self.continue_find(generation, next);
                let jump = first_hit_page.map_or_else(Task::none, |page| self.jump(page, false));
                Task::batch([more, jump])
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
        find.hits.clear();
        find.current = 0;
        find.scanned = 0;
        if find.query.trim().chars().count() < 2 {
            return Task::none();
        }
        if find.scope == Scope::Notes {
            for note in &doc.notes {
                let hay = format!("{} {}", note.quote, note.comment);
                if text::mentions(&hay, &find.query, find.whole, find.case) {
                    find.hits.push(text::Hit {
                        page: note.page,
                        rects: note.rects.clone(),
                        before: String::new(),
                        matched: hay,
                        after: String::new(),
                    });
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
        let known: Vec<(usize, PageText)> =
            (from..to).filter_map(|p| doc.texts.get(&p).map(|t| (p, t.clone()))).collect();
        let session = doc.index.clone();
        later(
            move || {
                let mut out = Vec::new();
                let Ok(mut session) = session.lock() else {
                    return out;
                };
                for page in from..to {
                    match known.iter().find(|(p, _)| *p == page) {
                        Some((_, text)) => out.push((page, text.clone())),
                        None => out.push((page, session.text(page))),
                    }
                }
                out
            },
            move |pages| Message::Find(FindMsg::Chunk(generation, to, pages)),
        )
    }
}
