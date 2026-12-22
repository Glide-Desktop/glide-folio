use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};

use super::*;
use crate::doc::{Hue, Mark, Target};

#[must_use]
pub fn sample(pages: usize) -> Vec<u8> {
    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();
    let font = doc.add_object(dictionary! { "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica" });
    let resources = doc.add_object(dictionary! { "Font" => dictionary! { "F1" => font } });
    let mut kids = Vec::new();
    let mut ids = Vec::new();
    for n in 0..pages {
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec!["F1".into(), 24.into()]),
                Operation::new("Td", vec![72.into(), 700.into()]),
                Operation::new("Tj", vec![Object::string_literal(format!("Workspaces page {}", n + 1))]),
                Operation::new("ET", vec![]),
            ],
        };
        let stream = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap_or_default()));
        let page = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => stream,
            "Resources" => resources,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
        });
        kids.push(page.into());
        ids.push(page);
    }
    if pages > 1 {
        let link = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Link",
            "Rect" => vec![72.into(), 690.into(), 300.into(), 730.into()],
            "Dest" => vec![ids[1].into(), "Fit".into()],
        });
        let highlight = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Highlight",
            "Rect" => vec![72.into(), 690.into(), 300.into(), 730.into()],
            "QuadPoints" => vec![72.into(), 730.into(), 300.into(), 730.into(), 72.into(), 690.into(), 300.into(), 690.into()],
            "C" => vec![0.4.into(), 0.73.into(), 0.38.into()],
            "Contents" => Object::string_literal("check"),
        });
        if let Ok(dict) = doc.get_dictionary_mut(ids[0]) {
            dict.set("Annots", vec![link.into(), highlight.into()]);
        }
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => pages as i64 }),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap_or_default();
    out
}

#[test]
fn a_pdf_opens_with_sizes_text_links_and_notes() {
    let mut engine = PdfEngine::from_bytes(sample(3), None, Format::Pdf, None).expect("opens");
    let opened = engine.opened().clone();
    assert_eq!(opened.pages.len(), 3);
    assert_eq!(opened.pages[0], Size { w: 612.0, h: 792.0 });
    let text = engine.text(1);
    assert_eq!(text.plain(), "Workspaces page 2");
    let first = &text.words[0].rect;
    assert!(first.y > 50.0 && first.y < 100.0, "top-left origin: {first:?}");
    let links = engine.links(0);
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].target, Target::Page(1));
    assert_eq!(opened.notes.len(), 1);
    assert_eq!(opened.notes[0].mark, Mark::Highlight);
    assert_eq!(opened.notes[0].hue, Hue::Green);
    assert_eq!(opened.notes[0].comment, "check");
    let image = engine.render(0, 0.5).expect("renders");
    assert_eq!((image.width(), image.height()), (306, 396));
    assert!(image.pixels().any(|p| p.0[0] < 128), "some ink on the page");
}

#[test]
fn garbage_is_damaged() {
    assert!(matches!(PdfEngine::from_bytes(b"not a pdf".to_vec(), None, Format::Pdf, None), Err(OpenError::Damaged)));
}

#[test]
fn strings_decode_from_utf16_and_dates_read() {
    assert_eq!(decode(&encode("Простір")), "Простір");
    assert_eq!(decode(b"plain"), "plain");
    assert_eq!(date("D:20261106104200+02'00'"), "2026-11-06T10:42");
}
