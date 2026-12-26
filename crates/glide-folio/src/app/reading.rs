use std::time::{Duration, Instant};

use glide_sdk::Shell;
use glide_sdk::widget::PageEvent;
use iced::Task;
use iced::widget::image::Handle;
use iced::widget::scrollable::{AbsoluteOffset, RelativeOffset};

use super::{App, Message, NoteMsg};
use crate::doc::{Link, Mark, PageText, Target};
use crate::i18n::Key;
use crate::reader::{GAP, Hover, MARGIN, Ocr, Tool, ZOOM_LEVELS};
use crate::store::{Layout, Memory, Paper, Tab, Zoom};

const SETTLE: Duration = Duration::from_millis(500);

#[must_use]
pub fn openable(uri: &str) -> bool {
    let scheme = uri.split_once(':').map(|(scheme, _)| scheme.to_ascii_lowercase());
    matches!(scheme.as_deref(), Some("http" | "https" | "mailto"))
}

#[derive(Debug, Clone, Copy)]
pub enum Skip {
    Tile((usize, usize, Paper)),
    Text(usize),
    Thumb(usize),
}

#[derive(Debug, Clone)]
pub enum Read {
    Library,
    Tile(u64, bool, (usize, usize, Paper), Option<Handle>),
    Thumb(u64, usize, Option<Handle>),
    Text(u64, usize, PageText, Vec<Link>),
    Skipped(u64, Skip),
    Scrolled(iced::Rectangle, AbsoluteOffset),
    Reflowed(f32),
    Scroll(i32),
    ThumbsScrolled(f32),
    Go(usize),
    Step(i32),
    PageInput(String),
    PageSubmit,
    Back,
    Forward,
    Tab(Tab),
    ToggleSide,
    Layout(Layout),
    Zoom(Zoom),
    ZoomBy(i32),
    ZoomLevel(usize),
    ZoomWheel(i8),
    Paper(Paper),
    KeepImages(bool),
    CoverAlone(bool),
    Crop(bool),
    Rtl(bool),
    Popover(bool),
    Page(usize, PageEvent),
    Follow(Target),
    Context(iced::Point),
}

impl App {
    #[must_use]
    pub fn page_area(&self, side: bool) -> iced::Size {
        let window = self.window.size;
        let panel = if side { crate::view::SIDEBAR + 1.0 } else { 0.0 };
        iced::Size::new(
            (window.width - panel).max(320.0),
            (window.height - glide_sdk::window::HEADER - glide_sdk::widget::STATUS_BAR).max(240.0),
        )
    }

    pub fn fit_viewport(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let size = self.page_area(doc.memory.side);
        if (doc.viewport.width - size.width).abs() > 0.5 || (doc.viewport.height - size.height).abs() > 0.5 {
            let from = doc.scroll;
            return self.resize(size, from);
        }
        Task::none()
    }

    fn resize(&mut self, size: iced::Size, from: f32) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        let stay = if doc.reflow() {
            doc.viewport = size;
            Task::none()
        } else {
            doc.resize(size);
            self.scroll_pages(from)
        };
        Task::batch([stay, self.request_visible(), self.request_thumbs()])
    }

    fn scroll_pages(&mut self, from: f32) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if (doc.scroll - from).abs() > 0.5 {
            doc.asked = Some((doc.scroll, Instant::now()));
        }
        iced::widget::operation::scroll_to(crate::view::PAGES_ID, AbsoluteOffset { x: doc.scroll_x, y: doc.scroll })
    }

    pub(super) fn scroll_to_page(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if doc.reflow() {
            return iced::widget::operation::snap_to(
                crate::view::PAGES_ID,
                RelativeOffset { x: 0.0, y: doc.memory.offset.clamp(0.0, 1.0) },
            );
        }
        if doc.memory.layout == Layout::Single {
            return Task::none();
        }
        let from = doc.scroll;
        doc.scroll = doc.within(doc.top_of(doc.page()) - MARGIN);
        self.scroll_pages(from)
    }

    pub(super) fn return_to_page(&mut self) -> Task<Message> {
        if let Some(doc) = self.doc.as_mut() {
            doc.scroll = 0.0;
        }
        Task::batch([self.relayout(), self.request_thumbs()])
    }

    fn relayout(&mut self) -> Task<Message> {
        let jump = self.scroll_to_page();
        Task::batch([jump, self.request_visible()])
    }

    pub(super) fn jump(&mut self, page: usize, remember: bool) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        doc.go(page, remember);
        if remember {
            doc.back_chip = doc.history.last().map(|from| (*from, Instant::now()));
        }
        Task::batch([self.scroll_to_page(), self.request_visible(), self.request_thumbs()])
    }

    pub fn read(&mut self, read: Read, shell: &mut Shell<Message>) -> Task<Message> {
        match read {
            Read::Library => return self.leave(super::After::Library, shell),
            Read::Tile(at, keep, key, handle) => return self.tile_ready(at, keep, key, handle),
            Read::Thumb(at, page, handle) => {
                if let Some(doc) = self.doc.as_mut().filter(|doc| at == doc.generation) {
                    doc.thumbs_pending.remove(&page);
                    if let Some(handle) = handle {
                        doc.thumbs.insert(page, handle);
                    }
                }
            }
            Read::Text(at, page, text, links) => self.text_ready(at, page, text, links),
            Read::Skipped(at, skip) => return self.skipped(at, skip),
            Read::Reflowed(offset) => {
                if let Some(doc) = self.doc.as_mut()
                    && offset.is_finite()
                {
                    doc.memory.offset = offset.clamp(0.0, 1.0);
                    doc.overflows = Some(doc.page());
                }
            }
            Read::Scroll(by) => return self.scroll_by(by, shell),
            Read::Scrolled(bounds, offset) => return self.scrolled(bounds, offset),
            Read::ThumbsScrolled(offset) => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.thumbs_scroll = offset;
                }
                return self.request_thumbs();
            }
            Read::Go(page) => return self.jump(page, false),
            Read::Step(by) => return self.step(by),
            Read::PageInput(text) => {
                self.page_input = Some(text.chars().filter(char::is_ascii_digit).take(5).collect());
            }
            Read::PageSubmit => {
                let wanted = self.page_input.take().and_then(|t| t.parse::<usize>().ok());
                return wanted.map_or_else(Task::none, |n| self.jump(n.saturating_sub(1), true));
            }
            Read::Back => return self.back(),
            Read::Forward => return self.forward(),
            Read::Tab(tab) => return self.show_tab(tab),
            Read::ToggleSide => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.memory.side = !doc.memory.side;
                }
                return Task::batch([self.fit_viewport(), self.request_thumbs()]);
            }
            Read::Layout(layout) => return self.lay_out(layout),
            Read::Zoom(zoom) => return self.arrange(|memory| memory.zoom = zoom),
            Read::ZoomBy(by) => return self.zoom_by(by),
            Read::ZoomWheel(by) => return self.zoom_by(i32::from(by)),
            Read::ZoomLevel(level) => {
                let percent = ZOOM_LEVELS[level.min(ZOOM_LEVELS.len() - 1)];
                return self.arrange(|memory| memory.zoom = Zoom::Percent(percent));
            }
            Read::Paper(paper) => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.memory.paper = paper;
                }
                return self.request_visible();
            }
            Read::KeepImages(on) => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.memory.keep_images = on;
                    doc.tiles.retain(|(_, _, paper), _| *paper == Paper::White);
                    doc.order.retain(|(_, _, paper)| *paper == Paper::White);
                }
                return self.request_visible();
            }
            Read::CoverAlone(on) => return self.arrange(|memory| memory.cover_alone = on),
            Read::Crop(on) => return self.arrange(|memory| memory.crop = on),
            Read::Rtl(on) => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.memory.rtl = on;
                }
            }
            Read::Popover(open) => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.popover = open;
                }
            }
            Read::Page(page, event) => return self.page_event(page, event, shell),
            Read::Follow(Target::Page(page)) => return self.jump(page, true),
            Read::Follow(Target::Uri(uri)) => {
                if openable(&uri) {
                    let _ = glide_sdk::system::open(&uri, crate::APP_ID);
                } else {
                    shell.toast(self.t(Key::LinkBlocked));
                }
            }
            Read::Context(point) => {
                let items = self.page_menu();
                shell.context_menu_at(point, items);
            }
        }
        Task::none()
    }

    fn tile_ready(&mut self, at: u64, keep: bool, key: (usize, usize, Paper), handle: Option<Handle>) -> Task<Message> {
        if let Some(doc) = self.doc.as_mut().filter(|doc| at == doc.generation) {
            if keep != doc.memory.keep_images && key.2 != Paper::White {
                doc.pending.remove(&key);
                return self.request_visible();
            }
            if let Some(handle) = handle {
                doc.store_tile(key, handle);
            } else {
                doc.pending.remove(&key);
                doc.failed.insert((key.0, key.1));
                if !doc.opened.broken.contains(&key.0) {
                    doc.opened.broken.push(key.0);
                }
            }
        }
        Task::none()
    }

    fn skipped(&mut self, at: u64, skip: Skip) -> Task<Message> {
        let Some(doc) = self.doc.as_mut().filter(|doc| at == doc.generation) else {
            return Task::none();
        };
        match skip {
            Skip::Tile(key) => {
                doc.pending.remove(&key);
            }
            Skip::Text(page) => {
                doc.texts_pending.remove(&page);
            }
            Skip::Thumb(page) => {
                doc.thumbs_pending.remove(&page);
                return self.request_thumbs();
            }
        }
        self.request_visible()
    }

    fn text_ready(&mut self, at: u64, page: usize, text: PageText, links: Vec<Link>) {
        if let Some(doc) = self.doc.as_mut().filter(|doc| at == doc.generation) {
            doc.texts_pending.remove(&page);
            if page == 0 && text.words.is_empty() && !doc.reflow() && doc.ocr == Ocr::Hidden {
                doc.ocr = Ocr::Offer;
            }
            if !text.words.is_empty() && doc.ocr == Ocr::Offer {
                doc.ocr = Ocr::Hidden;
            }
            doc.texts.insert(page, text);
            doc.links.insert(page, links);
        }
    }

    fn scroll_by(&mut self, by: i32, shell: &mut Shell<Message>) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if !doc.reflow() {
            return self.read(Read::Step(by), shell);
        }
        if doc.overflows != Some(doc.page()) {
            if doc.nudged == Some(doc.page()) {
                doc.nudged = None;
                return self.read(Read::Step(by), shell);
            }
            doc.nudged = Some(doc.page());
        }
        if doc.memory.offset >= 0.999 && by > 0 {
            return self.read(Read::Step(1), shell);
        }
        if doc.memory.offset <= 0.001 && by < 0 {
            if doc.page() == 0 {
                return Task::none();
            }
            let page = doc.page() - 1;
            doc.go(page, false);
            doc.memory.offset = 1.0;
            return self.scroll_to_page();
        }
        let distance = doc.viewport.height * 0.9 * by as f32;
        iced::widget::operation::scroll_by(crate::view::PAGES_ID, AbsoluteOffset { x: 0.0, y: distance })
    }

    fn scrolled(&mut self, bounds: iced::Rectangle, offset: AbsoluteOffset) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        if (doc.viewport.width - bounds.width).abs() > 1.0 || (doc.viewport.height - bounds.height).abs() > 1.0 {
            return self.resize(bounds.size(), offset.y);
        }
        doc.viewport = bounds.size();
        if let Some((asked, since)) = doc.asked.take()
            && since.elapsed() < SETTLE
            && (asked - offset.y).abs() > GAP
        {
            return Task::none();
        }
        doc.scroll = offset.y;
        doc.scroll_x = offset.x;
        let current = doc.page_at_centre();
        if current != doc.memory.page && doc.memory.layout != Layout::Single {
            doc.memory.page = current;
        }
        self.request_visible()
    }

    fn step(&mut self, by: i32) -> Task<Message> {
        let Some(doc) = self.doc.as_ref() else {
            return Task::none();
        };
        let stride = if doc.memory.layout == Layout::Spread { 2 } else { 1 };
        let page = (doc.page() as i64 + i64::from(by) * stride).clamp(0, doc.count() as i64 - 1) as usize;
        self.jump(page, false)
    }

    fn back(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        let Some(page) = doc.history.pop() else {
            return Task::none();
        };
        doc.future.push(doc.page());
        doc.back_chip = None;
        self.jump(page, false)
    }

    fn forward(&mut self) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        let Some(page) = doc.future.pop() else {
            return Task::none();
        };
        doc.history.push(doc.page());
        self.jump(page, false)
    }

    fn show_tab(&mut self, tab: Tab) -> Task<Message> {
        if let Some(doc) = self.doc.as_mut() {
            if doc.memory.tab != tab {
                doc.thumbs_scroll = 0.0;
            }
            doc.memory.tab = tab;
            doc.form = false;
        }
        self.request_thumbs()
    }

    fn lay_out(&mut self, layout: Layout) -> Task<Message> {
        if let Some(doc) = self.doc.as_mut().filter(|doc| doc.memory.layout == Layout::Single) {
            doc.scroll = 0.0;
        }
        self.arrange(|memory| memory.layout = layout)
    }

    fn arrange(&mut self, change: impl FnOnce(&mut Memory)) -> Task<Message> {
        if let Some(doc) = self.doc.as_mut() {
            change(&mut doc.memory);
        }
        self.relayout()
    }

    fn zoom_by(&mut self, by: i32) -> Task<Message> {
        let Some(doc) = self.doc.as_mut() else {
            return Task::none();
        };
        let current = doc.percent();
        let next = if by > 0 {
            ZOOM_LEVELS.iter().copied().find(|level| *level > current + 2).unwrap_or(ZOOM_LEVELS[ZOOM_LEVELS.len() - 1])
        } else {
            ZOOM_LEVELS.iter().rev().copied().find(|level| *level + 2 < current).unwrap_or(ZOOM_LEVELS[0])
        };
        doc.memory.zoom = Zoom::Percent(next);
        self.relayout()
    }

    fn page_event(&mut self, page: usize, event: PageEvent, shell: &mut Shell<Message>) -> Task<Message> {
        match event {
            PageEvent::Hover(zone) => {
                if let Some(doc) = self.doc.as_mut() {
                    let links = doc.links.get(&page).map_or(0, Vec::len);
                    doc.hover = zone.map(|zone| {
                        if zone < links {
                            Hover::Link(page, zone)
                        } else {
                            let pins: Vec<u64> = doc
                                .notes
                                .iter()
                                .filter(|n| n.page == page && n.mark == Mark::Comment)
                                .map(|n| n.id)
                                .collect();
                            Hover::Pin(page, pins.get(zone - links).copied().unwrap_or(0))
                        }
                    });
                }
                self.request_thumbs()
            }
            PageEvent::Click(x, y) => {
                let Some(doc) = self.doc.as_ref() else {
                    return Task::none();
                };
                if doc.placing.is_some() {
                    return self.form(super::Form::Drop(page, x, y), shell);
                }
                let link = doc
                    .links
                    .get(&page)
                    .and_then(|links| links.iter().find(|l| l.rect.contains(x, y)))
                    .map(|l| l.target.clone());
                if let Some(target) = link
                    && doc.tool.is_none_or(|t| t == Tool::Select)
                {
                    if let Target::Uri(_) = target {
                        return Task::none();
                    }
                    return self.read(Read::Follow(target), shell);
                }
                self.note(NoteMsg::Click(page, x, y), shell)
            }
            PageEvent::Select(words) => self.note(NoteMsg::Selected(page, words), shell),
            PageEvent::Stroke(points) => self.note(NoteMsg::Stroke(page, points), shell),
            PageEvent::Clear => self.note(NoteMsg::Clear, shell),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_web_and_mail_links_leave_the_document() {
        assert!(super::openable("https://glide.example/doc"));
        assert!(super::openable("HTTP://glide.example"));
        assert!(super::openable("mailto:someone@example.com"));
        assert!(!super::openable("file:///etc/passwd"));
        assert!(!super::openable("smb://server/share"));
        assert!(!super::openable("steam://run/1"));
        assert!(!super::openable("javascript:alert(1)"));
    }
}
