mod layout;
mod notes;
mod organizer;
mod signature;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use iced::widget::image::Handle;

pub use self::organizer::{OrgPage, Organizer};
pub use self::signature::{FREE_SIGNATURE_WIDTH, Signing, Stamp, fit_strokes, free_rect};
use crate::doc::text::Hit;
use crate::doc::{Field, FieldKind, Format, Hue, Link, Mark, Note, Opened, PageText, Rect};
use crate::store::{Layout, Memory, Paper, Zoom};
use crate::worker::Session;

pub const MARGIN: f32 = 24.0;
pub const GAP: f32 = 16.0;
pub const STEPS: [f32; 11] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0];
pub const ZOOM_LEVELS: [u16; 8] = [50, 75, 100, 125, 150, 200, 300, 400];
pub const TILE_LIMIT: usize = 18;
pub const THUMB_SCALE_WIDTH: f32 = 192.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Highlight,
    Underline,
    Strike,
    Comment,
    Ink,
    Text,
}

impl Tool {
    #[must_use]
    pub const fn mark(self) -> Option<Mark> {
        match self {
            Self::Highlight => Some(Mark::Highlight),
            Self::Underline => Some(Mark::Underline),
            Self::Strike => Some(Mark::Strike),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Text,
    Notes,
}

#[derive(Debug, Clone)]
pub struct Find {
    pub query: String,
    pub case: bool,
    pub whole: bool,
    pub scope: Scope,
    pub hits: Vec<Hit>,
    pub current: usize,
    pub scanned: usize,
    pub generation: u64,
    pub open: bool,
}

impl Find {
    #[must_use]
    pub fn new() -> Self {
        Self {
            query: String::new(),
            case: false,
            whole: false,
            scope: Scope::Text,
            hits: Vec::new(),
            current: 0,
            scanned: 0,
            generation: 0,
            open: true,
        }
    }
}

impl Default for Find {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Selection {
    pub page: usize,
    pub words: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hover {
    Link(usize, usize),
    Pin(usize, u64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Present {
    pub started: Instant,
    pub paused: Option<Instant>,
    pub moved: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ocr {
    Hidden,
    Offer,
    Starting,
    Running { done: usize, total: usize, tool: PathBuf, langs: String },
    Done,
}

pub struct Doc {
    pub path: PathBuf,
    pub name: String,
    pub opened: Opened,
    pub raster: Arc<Mutex<Session>>,
    pub index: Arc<Mutex<Session>>,
    pub generation: u64,
    pub memory: Memory,
    pub tiles: HashMap<(usize, usize, Paper), Handle>,
    pub order: VecDeque<(usize, usize, Paper)>,
    pub pending: HashSet<(usize, usize, Paper)>,
    pub failed: HashSet<(usize, usize)>,
    pub thumbs: HashMap<usize, Handle>,
    pub thumbs_pending: HashSet<usize>,
    pub texts: HashMap<usize, PageText>,
    pub texts_pending: HashSet<usize>,
    pub links: HashMap<usize, Vec<Link>>,
    pub notes: Vec<Note>,
    pub saved: Vec<Note>,
    pub find: Option<Find>,
    pub tool: Option<Tool>,
    pub hue: Hue,
    pub selection: Option<Selection>,
    pub focus: Option<u64>,
    pub draft: Option<(u64, String)>,
    pub history: Vec<usize>,
    pub future: Vec<usize>,
    pub back_chip: Option<(usize, Instant)>,
    pub hover: Option<Hover>,
    pub popover: bool,
    pub viewport: iced::Size,
    pub scroll: f32,
    pub scroll_x: f32,
    pub overflows: Option<usize>,
    pub nudged: Option<usize>,
    pub organizer: Option<Organizer>,
    pub present: Option<Present>,
    pub bare: bool,
    pub restore: Option<(Layout, Zoom)>,
    pub values: HashMap<String, String>,
    pub signing: Option<Signing>,
    pub placing: Option<Vec<Vec<(f32, f32)>>>,
    pub stamps: Vec<Stamp>,
    pub bytes: u64,
    pub form: bool,
    pub ocr: Ocr,
    pub step: i8,
    pub dpr: f32,
    pub undo: Vec<Vec<Note>>,
}

impl Doc {
    #[must_use]
    pub fn new(
        path: PathBuf, opened: Opened, raster: Session, index: Session, memory: Memory, generation: u64,
    ) -> Self {
        let name = crate::doc::name_of(&path);
        let notes = opened.notes.clone();
        let writable = opened.format.annotates_in_place() && !opened.info.encrypted && opened.view_only.is_none();
        let form = writable
            && opened.fields.iter().any(|f| {
                f.required && f.value.is_empty()
                    || matches!(f.kind, FieldKind::Signature { signed: false, stamped: false, .. })
            });
        let values = opened
            .fields
            .iter()
            .map(|f| {
                (
                    f.name.clone(),
                    match f.kind {
                        FieldKind::Check(on) => on.to_string(),
                        _ => f.value.clone(),
                    },
                )
            })
            .collect();
        let mut memory = memory;
        memory.pages = opened.pages.len();
        memory.page = memory.page.min(opened.pages.len().saturating_sub(1));
        Self {
            path,
            name,
            raster: Arc::new(Mutex::new(raster)),
            index: Arc::new(Mutex::new(index)),
            generation,
            memory,
            tiles: HashMap::new(),
            order: VecDeque::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            thumbs: HashMap::new(),
            thumbs_pending: HashSet::new(),
            texts: HashMap::new(),
            texts_pending: HashSet::new(),
            links: HashMap::new(),
            saved: notes.clone(),
            notes,
            find: None,
            tool: None,
            hue: Hue::Yellow,
            selection: None,
            focus: None,
            draft: None,
            history: Vec::new(),
            future: Vec::new(),
            back_chip: None,
            hover: None,
            popover: false,
            viewport: iced::Size::new(1000.0, 680.0),
            scroll: 0.0,
            scroll_x: 0.0,
            overflows: None,
            nudged: None,
            organizer: None,
            present: None,
            bare: false,
            restore: None,
            values,
            signing: None,
            placing: None,
            stamps: Vec::new(),
            bytes: 0,
            form,
            ocr: Ocr::Hidden,
            step: 0,
            dpr: 1.0,
            undo: Vec::new(),
            opened,
        }
    }

    #[must_use]
    pub fn count(&self) -> usize {
        self.opened.pages.len()
    }

    #[must_use]
    pub fn page(&self) -> usize {
        self.memory.page
    }

    pub fn leave_full_screen_mode(&mut self) {
        let Some((layout, zoom)) = self.restore else {
            return;
        };
        if self.present.is_some() {
            return;
        }
        self.memory.layout = layout;
        if self.bare {
            self.memory.zoom = Zoom::FitPage;
            self.restore = Some((layout, zoom));
            return;
        }
        self.memory.zoom = zoom;
        self.restore = None;
    }

    #[must_use]
    pub fn lasting_memory(&self) -> Memory {
        let mut memory = self.memory.clone();
        if let Some((layout, zoom)) = self.restore {
            memory.layout = layout;
            memory.zoom = zoom;
        }
        memory
    }

    pub fn go(&mut self, page: usize, remember: bool) -> usize {
        let page = page.min(self.count().saturating_sub(1));
        if remember && page != self.page() {
            self.history.push(self.page());
            self.future.clear();
        }
        self.step = match page.cmp(&self.page()) {
            std::cmp::Ordering::Greater => 1,
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
        };
        if page != self.memory.page {
            self.memory.offset = 0.0;
        }
        self.memory.page = page;
        page
    }

    #[must_use]
    pub fn hits_on(&self, page: usize) -> Vec<(Rect, bool)> {
        let Some(find) = &self.find else {
            return Vec::new();
        };
        find.hits
            .iter()
            .enumerate()
            .filter(|(_, hit)| hit.page == page)
            .flat_map(|(i, hit)| hit.rects.iter().map(move |r| (*r, i == find.current)))
            .collect()
    }

    #[must_use]
    pub fn required_empty(&self) -> usize {
        self.opened
            .fields
            .iter()
            .filter(|f| f.required && !matches!(f.kind, FieldKind::Signature { .. }))
            .filter(|f| self.values.get(&f.name).is_none_or(|v| v.is_empty() || v == "false"))
            .count()
    }

    #[must_use]
    pub fn filled(&self) -> (usize, usize) {
        let fields: Vec<&Field> =
            self.opened.fields.iter().filter(|f| !matches!(f.kind, FieldKind::Signature { .. })).collect();
        let done =
            fields.iter().filter(|f| self.values.get(&f.name).is_some_and(|v| !v.is_empty() && v != "false")).count();
        (done, fields.len())
    }

    #[must_use]
    pub fn form_dirty(&self) -> bool {
        !self.stamps.is_empty()
            || self.opened.fields.iter().any(|f| {
                let original = match f.kind {
                    FieldKind::Check(on) => on.to_string(),
                    _ => f.value.clone(),
                };
                self.values.get(&f.name).is_some_and(|v| *v != original)
            })
    }

    #[must_use]
    pub fn stamped(&self, field: usize) -> bool {
        self.stamps.iter().any(|stamp| stamp.field == Some(field))
            || self
                .opened
                .fields
                .get(field)
                .is_some_and(|f| matches!(f.kind, FieldKind::Signature { stamped: true, .. }))
    }

    #[must_use]
    pub fn keeps_notes(&self) -> bool {
        !self.opened.info.encrypted
            && (self.opened.format == Format::Pdf || crate::doc::convert::tool_for(self.opened.format).is_some())
    }

    #[must_use]
    pub fn editable(&self) -> bool {
        self.opened.format.annotates_in_place() && !self.opened.info.encrypted && self.opened.view_only.is_none()
    }

    #[must_use]
    pub fn reflow(&self) -> bool {
        self.opened.format == Format::Epub
    }

    #[must_use]
    pub fn has_text(&self) -> bool {
        self.texts.values().any(|t| !t.words.is_empty())
    }
}

pub fn tint(image: &mut image::RgbaImage, paper: Paper, keep: &[(u32, u32, u32, u32)]) {
    let (face, ink): ([f32; 3], [f32; 3]) = match paper {
        Paper::White => return,
        Paper::Sepia => ([246.0, 239.0, 223.0], [59.0, 48.0, 34.0]),
        Paper::Night => ([29.0, 28.0, 32.0], [222.0, 219.0, 213.0]),
    };
    let width = image.width();
    for (index, pixel) in image.pixels_mut().enumerate() {
        let (column, line) = (index as u32 % width, index as u32 / width);
        if keep.iter().any(|(left, top, w, h)| column >= *left && column < left + w && line >= *top && line < top + h) {
            continue;
        }
        let [red, green, blue, alpha] = pixel.0;
        let lum = (0.299 * f32::from(red) + 0.587 * f32::from(green) + 0.114 * f32::from(blue)) / 255.0;
        let dark = 1.0 - lum;
        let mix = |channel: usize| (face[channel] * (1.0 - dark) + ink[channel] * dark).round().clamp(0.0, 255.0) as u8;
        pixel.0 = [mix(0), mix(1), mix(2), alpha];
    }
}
