use iced::widget::image::Handle;

use super::*;
use crate::doc::{Format, Hue, Info, Mark, Note, Opened, Rect, Size};
use crate::store::{Layout, Memory, Paper, Zoom};
use crate::worker::Session;

#[test]
fn a_drawn_signature_keeps_its_shape_inside_the_box() {
    let pad = vec![vec![(20.0, 40.0), (200.0, 60.0)], vec![(100.0, 20.0), (120.0, 100.0)]];
    let target = Rect::new(300.0, 500.0, 200.0, 40.0);
    let fitted = fit_strokes(&pad, target);
    let points: Vec<(f32, f32)> = fitted.iter().flatten().copied().collect();
    assert!(points.iter().all(|(x, y)| target.contains(*x, *y)), "{points:?}");
    let width =
        points.iter().map(|p| p.0).fold(f32::MIN, f32::max) - points.iter().map(|p| p.0).fold(f32::MAX, f32::min);
    let height =
        points.iter().map(|p| p.1).fold(f32::MIN, f32::max) - points.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    assert!((width / height - 180.0 / 80.0).abs() < 0.01, "the strokes are scaled evenly, not stretched");
    let free = free_rect(&pad, Size { w: 612.0, h: 792.0 }, 600.0, 10.0);
    assert!(free.right() <= 612.0 && free.y >= 0.0, "a signature dropped at the edge stays on the page");
    assert!((free.h / free.w - 80.0 / 180.0).abs() < 0.01);
}

pub fn opened(pages: usize) -> Opened {
    Opened {
        format: Format::Pdf,
        pages: vec![Size { w: 612.0, h: 792.0 }; pages],
        labels: (1..=pages).map(|n| n.to_string()).collect(),
        info: Info::default(),
        outline: Vec::new(),
        fields: Vec::new(),
        notes: Vec::new(),
        bookmarks: Vec::new(),
        broken: Vec::new(),
        reflow: None,
        view_only: None,
        right_to_left: false,
    }
}

fn doc(pages: usize) -> Doc {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("glide-folio-reader-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("doc.pdf");
    std::fs::write(&path, crate::doc::pdf::tests::sample(pages)).unwrap();
    let raster = Session::local(&path, None).unwrap();
    let index = Session::local(&path, None).unwrap();
    Doc::new(path, opened(pages), raster, index, Memory::default(), 1)
}

#[test]
fn fit_width_fills_the_viewport_and_steps_round_up() {
    let mut doc = doc(3);
    doc.viewport = iced::Size::new(660.0, 600.0);
    assert!((doc.zoom() - 1.0).abs() < 0.01, "{}", doc.zoom());
    assert_eq!(STEPS[Doc::step_for(1.0, 1.0)], 1.0);
    assert_eq!(STEPS[Doc::step_for(1.1, 2.0)], 2.5);
    doc.memory.zoom = Zoom::Percent(125);
    assert!((doc.zoom() - 1.25).abs() < f32::EPSILON);
}

#[test]
fn fit_height_shows_the_whole_page_height_whatever_the_width() {
    let mut doc = doc(3);
    let tall = doc.widest().h;
    doc.memory.zoom = Zoom::FitHeight;
    for width in [400.0, 660.0, 1600.0] {
        doc.viewport = iced::Size::new(width, 600.0);
        assert!((doc.zoom() * tall - (600.0 - 2.0 * MARGIN)).abs() < 0.5, "width {width}: {}", doc.zoom());
    }
}

#[test]
fn a_book_reads_at_its_own_size_and_starts_each_chapter_at_the_top() {
    let mut doc = doc(4);
    doc.opened.format = Format::Epub;
    doc.viewport = iced::Size::new(1600.0, 900.0);
    assert_eq!(doc.percent(), 100, "the window width does not blow the text up");
    doc.memory.zoom = Zoom::Percent(125);
    assert_eq!(doc.percent(), 125);
    doc.memory.offset = 0.6;
    doc.go(1, false);
    assert!(doc.memory.offset.abs() < f32::EPSILON, "a new chapter opens at its beginning");
}

#[test]
fn the_page_at_the_viewport_centre_is_current() {
    let mut doc = doc(3);
    doc.viewport = iced::Size::new(660.0, 600.0);
    doc.memory.zoom = Zoom::Percent(100);
    assert_eq!(doc.page_at_centre(), 0);
    doc.scroll = doc.top_of(1) - 200.0;
    assert_eq!(doc.page_at_centre(), 1);
    assert_eq!(doc.visible(), vec![0, 1]);
    doc.scroll = doc.top_of(2);
    assert_eq!(doc.visible(), vec![1, 2]);
}

#[test]
fn spreads_keep_the_cover_alone_and_flip_for_right_to_left() {
    let mut doc = doc(3);
    doc.memory.layout = Layout::Spread;
    assert_eq!(doc.rows(), vec![vec![0], vec![1, 2]]);
    doc.memory.rtl = true;
    assert_eq!(doc.rows(), vec![vec![0], vec![2, 1]]);
    doc.memory.cover_alone = false;
    assert_eq!(doc.rows(), vec![vec![1, 0], vec![2]]);
}

#[test]
fn the_tile_cache_keeps_only_the_newest() {
    let mut doc = doc(1);
    for page in 0..TILE_LIMIT + 4 {
        doc.store_tile((page, 2, Paper::White), Handle::from_rgba(1, 1, vec![0, 0, 0, 255]));
    }
    assert_eq!(doc.tiles.len(), TILE_LIMIT);
    assert!(!doc.tiles.contains_key(&(0, 2, Paper::White)));
}

#[test]
fn history_records_jumps_and_undo_restores_notes() {
    let mut doc = doc(3);
    doc.go(2, true);
    assert_eq!(doc.history, vec![0]);
    doc.go(1, false);
    assert_eq!(doc.history, vec![0]);
    let note = Note {
        id: 1,
        page: 0,
        mark: Mark::Comment,
        hue: Hue::Yellow,
        rects: vec![],
        quote: String::new(),
        comment: "x".into(),
        author: String::new(),
        modified: String::new(),
        strokes: vec![],
    };
    doc.add_note(note);
    assert!(doc.dirty());
    doc.notes = doc.undo.pop().unwrap();
    assert!(!doc.dirty());
}

#[test]
fn the_organiser_selects_ranges_and_rotates_only_the_selection() {
    let mut org = Organizer::new(6);
    org.pick(1, false, false);
    org.pick(3, true, false);
    assert_eq!(org.selected.iter().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
    org.rotate(90);
    assert_eq!(org.pages[2].rotate, 90);
    assert_eq!(org.pages[0].rotate, 0);
    org.remove();
    assert_eq!(org.kept(), 3);
    assert_eq!(org.ops(false).len(), 3);
}

#[test]
fn night_paper_inverts_ink_but_keeps_images() {
    let mut image = image::RgbaImage::from_pixel(4, 2, image::Rgba([255, 255, 255, 255]));
    image.put_pixel(3, 1, image::Rgba([200, 30, 30, 255]));
    tint(&mut image, Paper::Night, &[(3, 0, 1, 2)]);
    assert_eq!(image.get_pixel(0, 0).0, [29, 28, 32, 255]);
    assert_eq!(image.get_pixel(3, 1).0, [200, 30, 30, 255]);
}
