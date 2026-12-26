use std::path::PathBuf;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

use super::super::pdf::{PdfEngine, annotation_ids, tests::sample};
use super::super::{Engine, Format, Hue, Mark, Note, Rect};
use super::form::{named_fields, set_values};
use super::*;

fn temp(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("glide-folio-write-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("doc.pdf");
    std::fs::write(&path, bytes).unwrap();
    path
}

fn appearance(doc: &mut Document, states: &[&str]) -> Object {
    let form = doc.add_object(Stream::new(
        dictionary! { "Type" => "XObject", "Subtype" => "Form", "BBox" => vec![0.into(), 0.into(), 10.into(), 10.into()] },
        Vec::new(),
    ));
    let mut normal = Dictionary::new();
    for state in states {
        normal.set(*state, form);
    }
    Object::Dictionary(dictionary! { "N" => normal })
}

fn form_sample() -> Vec<u8> {
    let mut doc = Document::load_mem(&sample(2)).unwrap();
    let pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
    let check_ap = appearance(&mut doc, &["On", "Off"]);
    let check = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Btn", "T" => Object::string_literal("agree"),
        "Rect" => vec![72.into(), 100.into(), 92.into(), 120.into()],
        "V" => "Off", "AS" => "Off", "AP" => check_ap,
    });
    let radio = doc.new_object_id();
    let mut kids = Vec::new();
    for (state, x) in [("A", 72), ("B", 120)] {
        let ap = appearance(&mut doc, &[state, "Off"]);
        kids.push(Object::Reference(doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Widget", "Parent" => radio, "P" => pages[0],
            "Rect" => vec![x.into(), 200.into(), (x + 20).into(), 220.into()],
            "AS" => "Off", "AP" => ap,
        })));
    }
    doc.objects.insert(
        radio,
        Object::Dictionary(dictionary! {
            "FT" => "Btn", "Ff" => 1i64 << 15, "T" => Object::string_literal("size"), "V" => "Off", "Kids" => kids.clone(),
        }),
    );
    let sign = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Sig", "T" => Object::string_literal("sign"),
        "Rect" => vec![300.into(), 100.into(), 500.into(), 160.into()],
    });
    let fruit = doc.add_object(dictionary! {
        "Type" => "Annot", "Subtype" => "Widget", "FT" => "Ch", "T" => Object::string_literal("fruit"),
        "Rect" => vec![72.into(), 300.into(), 200.into(), 320.into()],
        "Opt" => vec![
            Object::Array(vec![Object::string_literal("a"), Object::string_literal("Apple")]),
            Object::string_literal("Pear"),
        ],
        "V" => Object::string_literal("a"),
    });
    doc.get_dictionary_mut(pages[0]).unwrap().set("Annots", kids);
    doc.get_dictionary_mut(pages[1]).unwrap().set("Annots", vec![check.into(), sign.into(), fruit.into()]);
    let form = doc.add_object(dictionary! {
        "Fields" => vec![check.into(), radio.into(), sign.into(), fruit.into()],
        "DA" => Object::string_literal("/Helv 0 Tf 0 g"),
    });
    doc.catalog_mut().unwrap().set("AcroForm", form);
    let mut out = Vec::new();
    doc.save_to(&mut out).unwrap();
    out
}

fn name(doc: &Document, id: ObjectId, key: &[u8]) -> Vec<u8> {
    doc.get_dictionary(id).unwrap().get(key).unwrap().as_name().unwrap().to_vec()
}

#[test]
fn fields_without_a_page_link_land_on_the_page_that_lists_them_and_radios_offer_their_states() {
    let path = temp("fields", &form_sample());
    let engine = PdfEngine::open(&path, None, Format::Pdf, None).unwrap();
    let fields = &engine.opened().fields;
    let find = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    assert_eq!(find("agree").page, 1);
    assert_eq!(find("sign").page, 1);
    let super::super::FieldKind::Radio(states) = &find("size").kind else { panic!("a radio group") };
    let names: Vec<&str> = states.iter().map(|(state, _)| state.as_str()).collect();
    assert_eq!(names, ["A", "B"]);
    assert!(states[1].1.x > states[0].1.x + 30.0, "each state sits over its own button");
    assert_eq!(find("size").value, "");
    let super::super::FieldKind::Choice(options) = &find("fruit").kind else { panic!("a choice") };
    assert_eq!((options[0].value.as_str(), options[0].label.as_str()), ("a", "Apple"));
    assert_eq!((options[1].value.as_str(), options[1].label.as_str()), ("Pear", "Pear"));
    assert_eq!(find("fruit").value, "a", "the stored value is the export value");
}

#[test]
fn filling_keeps_the_original_bytes_and_uses_each_widgets_own_states() {
    let original = form_sample();
    let path = temp("fill", &original);
    let values = vec![("agree".to_string(), "true".to_string()), ("size".to_string(), "B".to_string())];
    fill(&path, &values, &[], None, &path).unwrap();
    let saved = std::fs::read(&path).unwrap();
    assert!(saved.starts_with(&original), "an incremental update appends to the signed bytes");
    let doc = Document::load(&path).unwrap();
    let (_, named) = named_fields(&doc);
    let id = |n: &str| named.iter().find(|(_, name)| name == n).unwrap().0;
    assert_eq!(name(&doc, id("agree"), b"V"), b"On");
    assert_eq!(name(&doc, id("agree"), b"AS"), b"On");
    assert_eq!(name(&doc, id("size"), b"V"), b"B");
    let kids: Vec<ObjectId> = doc
        .get_dictionary(id("size"))
        .unwrap()
        .get(b"Kids")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_reference().unwrap())
        .collect();
    assert_eq!(name(&doc, kids[0], b"AS"), b"Off");
    assert_eq!(name(&doc, kids[1], b"AS"), b"B");
    let mut again = doc;
    assert!(!set_values(&mut again, &named, &values), "unchanged values leave the fields alone");
}

#[test]
fn a_form_with_indirect_lists_is_filled_and_an_unknown_field_is_an_error() {
    let mut doc = Document::load_mem(&form_sample()).unwrap();
    let form = doc.catalog().unwrap().get(b"AcroForm").unwrap().as_reference().unwrap();
    let fields = doc.get_dictionary(form).unwrap().get(b"Fields").unwrap().clone();
    let radio = fields.as_array().unwrap()[1].as_reference().unwrap();
    let kids = doc.get_dictionary(radio).unwrap().get(b"Kids").unwrap().clone();
    let fields = doc.add_object(fields);
    let kids = doc.add_object(kids);
    doc.get_dictionary_mut(form).unwrap().set("Fields", fields);
    doc.get_dictionary_mut(radio).unwrap().set("Kids", kids);
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    let path = temp("indirect", &bytes);
    let values = [("agree".to_string(), "true".to_string()), ("size".to_string(), "B".to_string())];
    fill(&path, &values, &[], None, &path).unwrap();
    let engine = PdfEngine::open(&path, None, Format::Pdf, None).unwrap();
    let find = |name: &str| engine.opened().fields.iter().find(|f| f.name == name).unwrap();
    assert_eq!(find("agree").kind, super::super::FieldKind::Check(true));
    assert_eq!(find("size").value, "B");
    let before = std::fs::read(&path).unwrap();
    let lost = [("missing".to_string(), "typed".to_string())];
    assert_eq!(fill(&path, &lost, &[], None, &path), Err(WriteError::Unreadable));
    assert_eq!(std::fs::read(&path).unwrap(), before, "a failed save leaves the file alone");
}

#[test]
fn dropping_a_page_drops_its_fields_and_the_page_itself() {
    let path = temp("organise-fields", &form_sample());
    let original = Document::load(&path).unwrap();
    let first = *original.get_pages().values().next().unwrap();
    let target = path.with_file_name("kept.pdf");
    organize(&path, &[PageOp { source: PageSource::Here(1), rotate: 0 }], &target).unwrap();
    let doc = Document::load(&target).unwrap();
    assert_eq!(doc.get_pages().len(), 1);
    assert!(doc.get_object(first).is_err(), "the dropped page is gone from the file");
    let (_, fields) = named_fields(&doc);
    let names: Vec<&str> = fields.iter().map(|(_, name)| name.as_str()).collect();
    assert!(names.contains(&"agree") && names.contains(&"sign"), "{names:?}");
    assert!(!names.contains(&"size"), "the radio group lived on the dropped page: {names:?}");
    let engine = PdfEngine::open(&target, None, Format::Pdf, None).unwrap();
    assert!(engine.opened().fields.iter().all(|field| field.page == 0));
}

#[test]
fn fields_of_an_inserted_page_join_the_form_under_their_own_names() {
    let path = temp("organise-join", &form_sample());
    let other = temp("organise-join-other", &form_sample());
    let target = path.with_file_name("joined.pdf");
    let ops =
        [PageOp { source: PageSource::Here(1), rotate: 0 }, PageOp { source: PageSource::Other(other, 1), rotate: 0 }];
    organize(&path, &ops, &target).unwrap();
    let doc = Document::load(&target).unwrap();
    let (_, fields) = named_fields(&doc);
    let names: Vec<&str> = fields.iter().map(|(_, name)| name.as_str()).collect();
    assert!(names.contains(&"agree") && names.contains(&"agree (2)"), "{names:?}");
    let (id, _) = fields.iter().find(|(_, name)| name == "agree (2)").unwrap();
    assert!(doc.get_dictionary(*id).unwrap().has(b"DA"), "the inserted field keeps its default appearance");
}

#[test]
fn signatures_placed_anywhere_add_up_instead_of_replacing_each_other() {
    let path = temp("free-sign", &sample(1));
    let signature = |x: f32| Signature {
        field: None,
        page: 0,
        rect: Rect::new(x, 600.0, 120.0, 40.0),
        strokes: vec![vec![(x + 10.0, 610.0), (x + 100.0, 630.0)]],
    };
    fill(&path, &[], &[signature(100.0)], None, &path).unwrap();
    fill(&path, &[], &[signature(300.0)], None, &path).unwrap();
    let doc = Document::load(&path).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let stamps = annotation_ids(&doc, page)
        .into_iter()
        .filter(|id| {
            doc.get_dictionary(*id).ok().and_then(|d| d.get(b"Subtype").ok()).and_then(|s| s.as_name().ok())
                == Some(b"Stamp")
        })
        .count();
    assert_eq!(stamps, 2);
}

#[test]
fn a_placed_signature_is_known_as_stamped_after_reopening() {
    let path = temp("stamped", &form_sample());
    let signature = Signature {
        field: Some("sign".into()),
        page: 1,
        rect: Rect::new(300.0, 632.0, 200.0, 60.0),
        strokes: vec![vec![(310.0, 650.0), (400.0, 640.0)]],
    };
    fill(&path, &[], &[signature], None, &path).unwrap();
    let engine = PdfEngine::open(&path, None, Format::Pdf, None).unwrap();
    let sign = engine.opened().fields.iter().find(|f| f.name == "sign").unwrap();
    assert!(matches!(sign.kind, super::super::FieldKind::Signature { signed: false, stamped: true, .. }));
}

#[test]
fn every_stroke_of_an_ink_note_survives_a_save() {
    let path = temp("ink", &sample(1));
    let ink = Note {
        id: 1 << 40,
        page: 0,
        mark: Mark::Ink,
        hue: Hue::Red,
        rects: Vec::new(),
        quote: String::new(),
        comment: String::new(),
        author: String::new(),
        modified: String::new(),
        strokes: vec![vec![(10.0, 10.0), (40.0, 20.0)], vec![(100.0, 100.0), (120.0, 140.0), (150.0, 130.0)]],
    };
    save_notes(&path, &path, &[ink]).unwrap();
    let reopened = PdfEngine::open(&path, None, Format::Pdf, None).unwrap();
    let read = &reopened.opened().notes[0];
    assert_eq!(read.strokes.len(), 2);
    assert_eq!(read.strokes[1].len(), 3);
    assert!((read.strokes[1][2].0 - 150.0).abs() < 0.5 && (read.strokes[1][2].1 - 130.0).abs() < 0.5);
}

#[test]
fn rotated_geometry_round_trips_through_the_renderer() {
    for rotate in [0, 90, 180, 270] {
        let geometry = Geometry { x0: 10.0, y0: 20.0, w: 600.0, h: 800.0, rotate };
        let (x, y) = geometry.to_pdf(0.0, 0.0);
        assert!(x >= 10.0 && y >= 20.0 && x <= 610.0 && y <= 820.0, "{rotate}: {x} {y}");
    }
    let top_left = Geometry { x0: 0.0, y0: 0.0, w: 612.0, h: 792.0, rotate: 0 }.to_pdf(0.0, 0.0);
    assert_eq!(top_left, (0.0, 792.0));
}

#[test]
fn new_notes_are_written_as_standard_annotations_and_read_back() {
    let path = temp("notes", &sample(2));
    let mut engine = PdfEngine::open(&path, None, Format::Pdf, None).unwrap();
    let text = engine.text(1);
    let rect = text.words[0].rect;
    let mut notes = engine.opened().notes.clone();
    notes[0].comment = "changed".into();
    notes.push(Note {
        id: 7,
        page: 1,
        mark: Mark::Underline,
        hue: Hue::Blue,
        rects: vec![rect],
        quote: "Workspaces".into(),
        comment: String::new(),
        author: "Ви".into(),
        modified: String::new(),
        strokes: Vec::new(),
    });
    save_notes(&path, &path, &notes).unwrap();
    let reopened = PdfEngine::open(&path, None, Format::Pdf, None).unwrap();
    let read = &reopened.opened().notes;
    assert_eq!(read.len(), 2);
    assert_eq!(read[0].comment, "changed");
    let underline = read.iter().find(|n| n.mark == Mark::Underline).unwrap();
    assert_eq!(underline.page, 1);
    assert_eq!(underline.hue, Hue::Blue);
    assert_eq!(underline.author, "Ви");
    assert!((underline.rects[0].x - rect.x).abs() < 0.5 && (underline.rects[0].y - rect.y).abs() < 0.5);
    save_notes(&path, &path, &[]).unwrap();
    assert!(PdfEngine::open(&path, None, Format::Pdf, None).unwrap().opened().notes.is_empty());
    assert_eq!(PdfEngine::open(&path, None, Format::Pdf, None).unwrap().links(0).len(), 1);
}

#[test]
fn the_organiser_reorders_rotates_drops_and_inserts_pages() {
    let path = temp("organise", &sample(3));
    let other = temp("organise-other", &sample(2));
    let target = path.with_file_name("copy.pdf");
    let ops = vec![
        PageOp { source: PageSource::Here(2), rotate: 90 },
        PageOp { source: PageSource::Other(other.clone(), 1), rotate: 0 },
        PageOp { source: PageSource::Here(0), rotate: 0 },
        PageOp { source: PageSource::Other(other, 1), rotate: 90 },
    ];
    organize(&path, &ops, &target).unwrap();
    let mut copy = PdfEngine::open(&target, None, Format::Pdf, None).unwrap();
    assert_eq!(copy.opened().pages.len(), 4);
    assert_eq!(copy.opened().pages[1], super::super::Size { w: 612.0, h: 792.0 });
    assert_eq!(copy.opened().pages[3], super::super::Size { w: 792.0, h: 612.0 }, "a page used twice turns alone");
    assert_eq!(copy.opened().pages[0], super::super::Size { w: 792.0, h: 612.0 });
    assert_eq!(copy.text(0).plain(), "Workspaces page 3");
    assert_eq!(copy.text(1).plain(), "Workspaces page 2");
    assert_eq!(copy.text(2).plain(), "Workspaces page 1");
    assert_eq!(PdfEngine::open(&path, None, Format::Pdf, None).unwrap().opened().pages.len(), 3);
}

#[test]
fn a_drawn_signature_becomes_a_stamp_with_its_own_appearance() {
    let path = temp("sign", &sample(1));
    let signature = Signature {
        field: Some("sign".into()),
        page: 0,
        rect: Rect::new(100.0, 600.0, 200.0, 60.0),
        strokes: vec![vec![(110.0, 640.0), (200.0, 620.0), (280.0, 650.0)]],
    };
    fill(&path, &[], std::slice::from_ref(&signature), None, &path).unwrap();
    fill(&path, &[], std::slice::from_ref(&signature), None, &path).unwrap();
    let doc = Document::load(&path).unwrap();
    let page = *doc.get_pages().values().next().unwrap();
    let stamps = annotation_ids(&doc, page)
        .into_iter()
        .filter(|id| {
            doc.get_dictionary(*id).ok().and_then(|d| d.get(b"Subtype").ok()).and_then(|s| s.as_name().ok())
                == Some(b"Stamp")
        })
        .count();
    assert_eq!(stamps, 1);
    let mut engine = PdfEngine::open(&path, None, Format::Pdf, None).unwrap();
    let image = engine.render(0, 1.0).unwrap();
    let inked = (100..300)
        .flat_map(|x| (600..660).map(move |y| (x, y)))
        .filter(|(x, y)| image.get_pixel(*x, *y).0[0] < 200)
        .count();
    assert!(inked > 60, "the strokes are drawn inside the signature box, {inked} dark pixels");
    let outside = (100..300).filter(|x| image.get_pixel(*x, 680).0[0] < 200).count();
    assert_eq!(outside, 0, "nothing is drawn below the box");
}

#[test]
fn a_field_listed_among_its_own_kids_is_visited_once() {
    let mut doc = Document::load_mem(&sample(1)).unwrap();
    let field = doc.new_object_id();
    doc.objects.insert(
        field,
        Object::Dictionary(dictionary! {
            "T" => Object::string_literal("loop"), "Kids" => vec![Object::Reference(field)],
        }),
    );
    let form = doc.add_object(dictionary! { "Fields" => vec![Object::Reference(field)] });
    doc.catalog_mut().unwrap().set("AcroForm", form);
    assert_eq!(named_fields(&doc).1, []);
}

#[test]
fn saving_through_a_link_changes_the_file_behind_it() {
    let real = temp("link", b"old");
    let link = real.with_file_name("link.pdf");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&real, &link).unwrap();
    write_file(b"new", &link).unwrap();
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(std::fs::read(&real).unwrap(), b"new");
    std::fs::remove_dir_all(real.parent().unwrap()).unwrap();
}
