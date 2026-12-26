mod fields;
pub(crate) mod structure;
#[cfg(test)]
pub mod tests;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::hayro_cmap::BfString;
use hayro::hayro_interpret::hayro_syntax::{LoadPdfError, Pdf};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache,
    InterpreterSettings, SoftMask, interpret_page,
};
use hayro::kurbo::{Affine, BezPath, Point};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use lopdf::{Document, Object, ObjectId};

use self::structure::structure;
use super::text::{self, Glyph};
use super::{Engine, Format, Info, Link, OpenError, Opened, PageText, Rect, Size};

pub const MANAGED: [&[u8]; 8] =
    [b"Highlight", b"Underline", b"StrikeOut", b"Squiggly", b"Text", b"Ink", b"FreeText", b"Popup"];

pub const SIGNATURE_STAMP: &str = "folio-signature:";

pub struct PdfEngine {
    pdf: Pdf,
    opened: Opened,
    transforms: Vec<Affine>,
    links: Vec<Vec<Link>>,
}

impl PdfEngine {
    pub fn open(
        path: &Path, password: Option<&str>, format: Format, view_only: Option<PathBuf>,
    ) -> Result<Self, OpenError> {
        let bytes = std::fs::read(path).map_err(|error| OpenError::Io(error.to_string()))?;
        Self::from_bytes(bytes, password, format, view_only)
    }

    pub fn from_bytes(
        bytes: Vec<u8>, password: Option<&str>, format: Format, view_only: Option<PathBuf>,
    ) -> Result<Self, OpenError> {
        let lo = load_structure(&bytes, password);
        let content_end = bytes.iter().rposition(|b| !b.is_ascii_whitespace()).map_or(0, |at| at + 1);
        let original = match Pdf::new_with_password(bytes, password.unwrap_or("")) {
            Ok(pdf) => pdf,
            Err(LoadPdfError::Decryption(_)) => return Err(OpenError::Locked { wrong: password.is_some() }),
            Err(LoadPdfError::Invalid) => return Err(OpenError::Damaged),
        };
        let encrypted = lo.as_ref().is_some_and(|doc| doc.trailer.get(b"Encrypt").is_ok()) || password.is_some();
        let pdf = lo
            .as_ref()
            .and_then(render_copy)
            .and_then(|copy| Pdf::new(copy).ok())
            .filter(|copy| copy.pages().len() == original.pages().len())
            .unwrap_or(original);
        let pages = pdf.pages();
        if pages.is_empty() {
            return Err(OpenError::Damaged);
        }
        let sizes: Vec<Size> = pages
            .iter()
            .map(|page| {
                let (w, h) = page.render_dimensions();
                Size { w, h }
            })
            .collect();
        let transforms: Vec<Affine> = pages.iter().map(|page| page.initial_transform(true).to_kurbo()).collect();
        let mut info = metadata(&pdf);
        info.encrypted = encrypted;
        let mut opened = Opened {
            format,
            labels: (1..=sizes.len()).map(|n| n.to_string()).collect(),
            pages: sizes,
            info,
            outline: Vec::new(),
            fields: Vec::new(),
            notes: Vec::new(),
            bookmarks: Vec::new(),
            broken: Vec::new(),
            reflow: None,
            view_only,
            right_to_left: false,
        };
        let mut links = vec![Vec::new(); opened.pages.len()];
        if let Some(doc) = lo.as_ref() {
            structure(doc, content_end, &transforms, &mut opened, &mut links);
        }
        Ok(Self { pdf, opened, transforms, links })
    }
}

impl PdfEngine {
    fn draw<'a>(
        &'a self, page: usize, scale: f32, cache: &RenderCache<'a>,
    ) -> std::thread::Result<Option<image::RgbaImage>> {
        let pages = self.pdf.pages();
        let Some(page) = pages.get(page) else {
            return Ok(None);
        };
        catch_unwind(AssertUnwindSafe(|| {
            let pixmap = render(
                page,
                cache,
                &InterpreterSettings::default(),
                &RenderSettings::default(),
                &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
            );
            let (w, h) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
            image::RgbaImage::from_raw(w, h, pixmap.data_as_u8_slice().to_vec())
        }))
    }

    fn read<'a>(&'a self, index: usize, cache: &InterpreterCache<'a>) -> std::thread::Result<PageText> {
        let pages = self.pdf.pages();
        let Some(page) = pages.get(index) else {
            return Ok(PageText::default());
        };
        let transform = self.transforms.get(index).copied().unwrap_or(Affine::IDENTITY);
        let crop = page.intersected_crop_box();
        let (w, h) = page.base_dimensions();
        let upright = Affine::new([1.0, 0.0, 0.0, -1.0, 0.0, f64::from(h)]) * Affine::translate((-crop.x0, -crop.y0));
        let rotation = transform * upright.inverse();
        catch_unwind(AssertUnwindSafe(|| {
            let mut context = Context::new(
                upright,
                hayro::kurbo::Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
                cache,
                page.xref(),
                InterpreterSettings::default(),
            );
            let mut device = Collector::default();
            interpret_page(page, &mut context, &mut device);
            let mut found = text::words(&device.glyphs, device.images);
            if rotation != Affine::IDENTITY {
                for word in &mut found.words {
                    word.rect = rotate(rotation, &word.rect);
                }
                for image in &mut found.images {
                    *image = rotate(rotation, image);
                }
            }
            found
        }))
    }
}

impl Engine for PdfEngine {
    fn opened(&self) -> &Opened {
        &self.opened
    }

    fn render(&mut self, page: usize, scale: f32) -> Option<image::RgbaImage> {
        self.draw(page, scale, &RenderCache::new()).ok().flatten()
    }

    fn text(&mut self, page: usize) -> PageText {
        self.read(page, &InterpreterCache::new()).unwrap_or_default()
    }

    fn links(&mut self, page: usize) -> Vec<Link> {
        self.links.get(page).cloned().unwrap_or_default()
    }
}

const CACHED_PAGES: u32 = 100;

#[derive(Default)]
struct Caches {
    render: RenderCache<'static>,
    text: InterpreterCache<'static>,
    pages: u32,
}

pub struct KeptPdf {
    engine: &'static PdfEngine,
    caches: Caches,
}

impl KeptPdf {
    #[must_use]
    pub fn new(engine: PdfEngine) -> Self {
        Self { engine: Box::leak(Box::new(engine)), caches: Caches::default() }
    }

    fn turn(&mut self) {
        if self.caches.pages >= CACHED_PAGES {
            self.caches = Caches::default();
        }
        self.caches.pages += 1;
    }
}

impl Engine for KeptPdf {
    fn opened(&self) -> &Opened {
        &self.engine.opened
    }

    fn render(&mut self, page: usize, scale: f32) -> Option<image::RgbaImage> {
        self.turn();
        self.engine.draw(page, scale, &self.caches.render).unwrap_or_else(|_| {
            self.caches = Caches::default();
            None
        })
    }

    fn text(&mut self, page: usize) -> PageText {
        self.turn();
        self.engine.read(page, &self.caches.text).unwrap_or_else(|_| {
            self.caches = Caches::default();
            PageText::default()
        })
    }

    fn links(&mut self, page: usize) -> Vec<Link> {
        self.engine.links.get(page).cloned().unwrap_or_default()
    }
}

#[derive(Default)]
struct Collector {
    glyphs: Vec<Glyph>,
    images: Vec<Rect>,
}

impl Device<'_> for Collector {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'_>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'_>>, _: BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, '_>, props: DrawProps<'_>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let transform = props.transform * glyph.transform();
            let origin = transform * Point::ZERO;
            let up = transform * Point::new(0.0, 1000.0);
            let size = ((up.x - origin.x).hypot(up.y - origin.y)) as f32;
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => continue,
            };
            self.glyphs.push(Glyph { text, x: origin.x as f32, baseline: origin.y as f32, size, advance: None });
        }
    }

    fn draw_image(&mut self, _: Image<'_, '_>, props: ImageDrawProps<'_>) {
        let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)].map(|(x, y)| props.transform * Point::new(x, y));
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in corners {
            x0 = x0.min(p.x);
            y0 = y0.min(p.y);
            x1 = x1.max(p.x);
            y1 = y1.max(p.y);
        }
        if x1 - x0 > 24.0 && y1 - y0 > 24.0 {
            self.images.push(Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32));
        }
    }
}

fn load_structure(bytes: &[u8], password: Option<&str>) -> Option<Document> {
    let mut doc = Document::load_mem(bytes).ok()?;
    if doc.is_encrypted()
        && let Some(password) = password
    {
        doc.decrypt(password).ok()?;
    }
    Some(doc)
}

fn render_copy(doc: &Document) -> Option<Vec<u8>> {
    let mut copy = doc.clone();
    let pages: Vec<ObjectId> = copy.get_pages().values().copied().collect();
    let mut stripped = false;
    for page in pages {
        let annots = annotation_ids(&copy, page);
        let keep: Vec<Object> = annots
            .iter()
            .filter(|id| {
                !copy
                    .get_dictionary(**id)
                    .ok()
                    .and_then(|d| d.get(b"Subtype").ok())
                    .and_then(|s| s.as_name().ok())
                    .is_some_and(|name| MANAGED.contains(&name))
            })
            .map(|id| Object::Reference(*id))
            .collect();
        if keep.len() != annots.len()
            && let Ok(dict) = copy.get_dictionary_mut(page)
        {
            dict.set("Annots", Object::Array(keep));
            stripped = true;
        }
    }
    if !stripped {
        return None;
    }
    copy.trailer.remove(b"Encrypt");
    let mut out = Vec::new();
    copy.save_to(&mut out).ok()?;
    Some(out)
}

#[must_use]
pub fn annotation_ids(doc: &Document, page: ObjectId) -> Vec<ObjectId> {
    let Ok(dict) = doc.get_dictionary(page) else {
        return Vec::new();
    };
    let annots = match dict.get(b"Annots") {
        Ok(Object::Reference(id)) => doc.get_object(*id).ok().and_then(|o| o.as_array().ok()).cloned(),
        Ok(Object::Array(items)) => Some(items.clone()),
        _ => None,
    };
    annots.unwrap_or_default().iter().filter_map(|item| item.as_reference().ok()).collect()
}

#[must_use]
pub fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xfe, 0xff]) {
        let units: Vec<u16> = rest.chunks_exact(2).map(|pair| u16::from_be_bytes([pair[0], pair[1]])).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

#[must_use]
pub fn encode(text: &str) -> Vec<u8> {
    if text.is_ascii() {
        return text.as_bytes().to_vec();
    }
    let mut out = vec![0xfe, 0xff];
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_be_bytes());
    }
    out
}

#[must_use]
pub fn date(raw: &str) -> String {
    let digits: String = raw.trim_start_matches("D:").chars().take_while(char::is_ascii_digit).collect();
    if digits.len() < 8 {
        return String::new();
    }
    let part = |range: std::ops::Range<usize>| digits.get(range).unwrap_or("00").to_string();
    format!("{}-{}-{}T{}:{}", part(0..4), part(4..6), part(6..8), part(8..10), part(10..12))
}

fn metadata(pdf: &Pdf) -> Info {
    let meta = pdf.metadata();
    let text = |value: &Option<Box<[u8]>>| value.as_deref().map(decode).unwrap_or_default();
    let when = |value: &Option<hayro::hayro_interpret::hayro_syntax::object::DateTime>| {
        value
            .as_ref()
            .map(|d| format!("{:04}-{:02}-{:02}T{:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute))
            .unwrap_or_default()
    };
    Info {
        title: text(&meta.title),
        author: text(&meta.author),
        subject: text(&meta.subject),
        creator: text(&meta.creator),
        producer: text(&meta.producer),
        created: when(&meta.creation_date),
        modified: when(&meta.modification_date),
        version: version_name(&format!("{:?}", pdf.version())),
        print: true,
        copy: true,
        ..Info::default()
    }
}

fn rotate(rotation: Affine, rect: &Rect) -> Rect {
    let corners = [(rect.x, rect.y), (rect.right(), rect.bottom())]
        .map(|(x, y)| rotation * Point::new(f64::from(x), f64::from(y)));
    let (x0, x1) = (corners[0].x.min(corners[1].x), corners[0].x.max(corners[1].x));
    let (y0, y1) = (corners[0].y.min(corners[1].y), corners[0].y.max(corners[1].y));
    Rect::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32)
}

fn version_name(debug: &str) -> String {
    let digits: String = debug.chars().filter(char::is_ascii_digit).collect();
    match digits.len() {
        2 => format!("{}.{}", &digits[..1], &digits[1..]),
        _ => digits,
    }
}

#[must_use]
pub fn note_id(id: ObjectId) -> u64 {
    (u64::from(id.0) << 16) | u64::from(id.1)
}
