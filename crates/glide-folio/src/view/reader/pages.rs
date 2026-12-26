use glide_sdk::theme::TextStyle;
use glide_sdk::widget::{self as ui, Area, Layer, MarkStyle, Marked, PageTool};
use iced::widget::{Column, Row, Space, container, scrollable, stack, text_input};
use iced::{Alignment, Color, Element, Fill, Length, Padding, Vector};

use crate::app::{App, Form, Message, Read};
use crate::doc::{Field, FieldKind, Hue, Mark};
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::reader::{Doc, GAP, MARGIN, Tool};
use crate::store::Layout;
use crate::view::{PAGES_ID, hue_color, paper};

pub(super) fn at<'a>(content: impl Into<Element<'a, Message>>, x: f32, y: f32) -> Element<'a, Message> {
    container(content).padding(Padding { top: y, left: x, right: 0.0, bottom: 0.0 }).width(Fill).height(Fill).into()
}

fn area(rect: &crate::doc::Rect) -> Area {
    Area::new(rect.x, rect.y, rect.w, rect.h)
}

fn layer(app: &App, doc: &Doc, page: usize, zoom: f32) -> Layer {
    let paint = app.paint;
    let text = doc.texts.get(&page);
    let marks = doc
        .notes
        .iter()
        .filter(|n| n.page == page && matches!(n.mark, Mark::Highlight | Mark::Underline | Mark::Strike))
        .map(|n| Marked {
            areas: n.rects.iter().map(area).collect(),
            color: if n.mark == Mark::Underline && n.hue == Hue::Yellow {
                Color::from_rgb8(0xcf, 0x65, 0x24)
            } else {
                hue_color(n.hue)
            },
            style: match n.mark {
                Mark::Underline => MarkStyle::Under,
                Mark::Strike => MarkStyle::Strike,
                _ => MarkStyle::Fill,
            },
            focused: doc.focus == Some(n.id),
        })
        .collect();
    let selection = doc
        .selection
        .as_ref()
        .filter(|s| s.page == page)
        .and_then(|s| text.map(|t| crate::doc::text::line_rects(t, &s.words)))
        .unwrap_or_default()
        .iter()
        .map(area)
        .collect();
    let tool = match doc.tool {
        Some(Tool::Highlight | Tool::Underline | Tool::Strike) => PageTool::Mark,
        Some(Tool::Ink) => PageTool::Ink,
        Some(Tool::Comment | Tool::Text) => PageTool::Pin,
        _ => PageTool::Select,
    };
    Layer {
        scale: zoom,
        words: text.map(|t| t.words.iter().map(|w| area(&w.rect)).collect()).unwrap_or_default(),
        marks,
        hits: doc.hits_on(page).into_iter().map(|(r, current)| (area(&r), current)).collect(),
        selection,
        links: doc.links.get(&page).map(|l| l.iter().map(|l| area(&l.rect)).collect()).unwrap_or_default(),
        pins: doc
            .notes
            .iter()
            .filter(|n| n.page == page && n.mark == Mark::Comment)
            .filter_map(|n| n.rects.first().map(|r| ((r.x, r.y), hue_color(n.hue))))
            .collect(),
        strokes: doc
            .notes
            .iter()
            .filter(|n| n.page == page && n.mark == Mark::Ink)
            .flat_map(|n| n.strokes.iter().map(|stroke| (stroke.clone(), hue_color(n.hue))))
            .chain(
                doc.stamps
                    .iter()
                    .filter(|stamp| stamp.page == page)
                    .flat_map(|stamp| stamp.strokes.iter().map(|stroke| (stroke.clone(), paper(doc.memory.paper).ink))),
            )
            .collect(),
        tool,
        ink: hue_color(doc.hue),
        ring: paint.acc_bg(),
    }
}

fn field_control<'a>(
    app: &'a App, doc: &'a Doc, index: usize, field: &'a Field, w: f32, h: f32,
) -> Option<Element<'a, Message>> {
    let paint = app.paint;
    Some(match &field.kind {
        FieldKind::Choice(options) if !options.is_empty() => {
            let value = doc.values.get(&field.name).map(String::as_str).unwrap_or_default();
            let chosen = options
                .iter()
                .find(|option| option.value == value)
                .or_else(|| options.iter().find(|option| option.label == value))
                .cloned();
            let name = field.name.clone();
            let pick = ui::dropdown_compact(
                &paint,
                options.clone(),
                chosen,
                move |option| Message::Form(Form::Value(name.clone(), option.value)),
                w.max(48.0),
            );
            container(pick).width(w.max(48.0)).height(h).center_y(h).into()
        }
        FieldKind::Text | FieldKind::Choice(_) => {
            let value = doc.values.get(&field.name).cloned().unwrap_or_default();
            let name = field.name.clone();
            let input = text_input("", &value)
                .on_input(move |text| Message::Form(Form::Value(name.clone(), text)))
                .size((h * 0.62).clamp(9.0, 16.0))
                .padding(Padding::from([0.0, 6.0]))
                .style(move |_, status| ui::form_input_style(&paint, status, field.required && value.is_empty()));
            container(input).width(w).height(h).center_y(h).into()
        }
        FieldKind::Check(_) => {
            let on = doc.values.get(&field.name).is_some_and(|v| v == "true");
            container(ui::check_box(
                &paint,
                if on { ui::Check::On } else { ui::Check::Off },
                Some(Message::Form(Form::Toggle(field.name.clone()))),
            ))
            .width(w)
            .height(h)
            .center(Length::Shrink)
            .into()
        }
        FieldKind::Signature { signed: false, .. } if !doc.stamped(index) && doc.editable() => {
            ui::sign_here(&paint, app.t(Key::SignHere), w, h, Message::Form(Form::Sign(Some(index))))
        }
        FieldKind::Radio(_) | FieldKind::Signature { .. } => return None,
    })
}

fn form_overlay<'a>(app: &'a App, doc: &'a Doc, page: usize, zoom: f32) -> Option<Element<'a, Message>> {
    if !doc.form {
        return None;
    }
    let paint = app.paint;
    let mut layers: Vec<Element<'a, Message>> = Vec::new();
    for (index, field) in doc.opened.fields.iter().enumerate().filter(|(_, f)| f.page == page) {
        let (x, y, w, h) = (field.rect.x * zoom, field.rect.y * zoom, field.rect.w * zoom, field.rect.h * zoom);
        if let FieldKind::Radio(states) = &field.kind {
            let value = doc.values.get(&field.name).cloned().unwrap_or_default();
            for (state, rect) in states {
                let mark = ui::radio_mark(
                    &paint,
                    *state == value,
                    Some(Message::Form(Form::Value(field.name.clone(), state.clone()))),
                );
                let (w, h) = (rect.w * zoom, rect.h * zoom);
                layers.push(at(
                    container(mark).width(w).height(h).center(Length::Shrink),
                    rect.x * zoom,
                    rect.y * zoom,
                ));
            }
            continue;
        }
        if let Some(control) = field_control(app, doc, index, field, w, h) {
            layers.push(at(control, x, y));
        }
    }
    (!layers.is_empty()).then(|| stack(layers).into())
}

fn text_notes<'a>(doc: &'a Doc, page: usize, zoom: f32) -> Option<Element<'a, Message>> {
    let layers: Vec<Element<'a, Message>> = doc
        .notes
        .iter()
        .filter(|n| n.page == page && n.mark == Mark::Text && !n.comment.is_empty())
        .filter_map(|n| {
            let rect = n.rects.first()?;
            let words = iced::widget::text(n.comment.as_str())
                .size((12.0 * zoom).max(4.0))
                .color(paper(doc.memory.paper).ink)
                .width((rect.w * zoom).max(1.0));
            Some(at(words, rect.x * zoom, rect.y * zoom))
        })
        .collect();
    (!layers.is_empty()).then(|| stack(layers).into())
}

fn page<'a>(app: &'a App, doc: &'a Doc, index: usize, zoom: f32) -> Element<'a, Message> {
    let size = doc.size(index);
    let (w, h) = ((size.w * zoom).round(), (size.h * zoom).round());
    let mut over: Vec<Element<'a, Message>> =
        vec![ui::page_layer(layer(app, doc, index, zoom), w, h, move |event| Message::Read(Read::Page(index, event)))];
    if let Some(notes) = text_notes(doc, index, zoom) {
        over.push(notes);
    }
    if let Some(form) = form_overlay(app, doc, index, zoom) {
        over.push(form);
    }
    if doc.opened.broken.contains(&index) && doc.tile(index).is_none() {
        over.push(
            container(ui::empty_note(
                &app.paint,
                Icon::Broken,
                &i18n::fill(app.t(Key::PageBroken), &[("n", &(index + 1).to_string())]),
                "",
            ))
            .center(Fill)
            .into(),
        );
    }
    ui::page_sheet(&app.paint, doc.tile(index), paper(doc.memory.paper).face, w, h, Some(stack(over).into()))
}

#[must_use]
pub fn row_width(doc: &Doc, row: &[usize], zoom: f32) -> f32 {
    row.iter().map(|p| (doc.size(*p).w * zoom).round()).sum::<f32>() + 4.0 * row.len().saturating_sub(1) as f32
}

#[must_use]
pub fn content_width(viewport: f32, widest: f32) -> f32 {
    viewport.max(widest + 2.0 * MARGIN).floor()
}

#[must_use]
pub fn page_origin(doc: &Doc, index: usize) -> (f32, f32) {
    let zoom = doc.zoom();
    let rows = doc.rows();
    let at = Doc::row_of(&rows, index);
    let row = rows.get(at).cloned().unwrap_or_default();
    let width = row_width(doc, &row, zoom);
    let widest = rows.iter().map(|row| row_width(doc, row, zoom)).fold(0.0, f32::max);
    let column = content_width(doc.viewport.width, widest);
    let mut x = ((column - width) / 2.0).max(MARGIN) - doc.scroll_x;
    for p in &row {
        if *p == index {
            break;
        }
        x += (doc.size(*p).w * zoom).round() + 4.0;
    }
    if doc.memory.layout == Layout::Single {
        let h = (doc.size(index).h * zoom).round();
        return (x, ((doc.viewport.height - h) / 2.0).max(MARGIN));
    }
    (x, doc.top_of(index) - doc.scroll)
}

pub(super) fn pages<'a>(app: &'a App, doc: &'a Doc) -> Element<'a, Message> {
    let paint = app.paint;
    let zoom = doc.zoom();
    if doc.memory.layout == Layout::Single {
        let current = doc.page();
        let step = f32::from(doc.step);
        let sheet =
            glide_sdk::anim::animate(1.0, glide_sdk::anim::Speed::EXPAND, move |_| page(app, doc, current, zoom))
                .from(0.0)
                .keyed(current as u64)
                .offset(move |value| Vector::new(48.0 * step * (1.0 - value), 0.0));
        return container(sheet)
            .center(Fill)
            .style(move |_| glide_sdk::glide_iced::style::rounded(paint.sunken_bg(), 0.0))
            .into();
    }
    let rows = doc.rows();
    let heights = doc.row_heights(&rows);
    let tops = Doc::row_tops(&heights);
    let (from, to) = (doc.scroll - doc.viewport.height, doc.scroll + doc.viewport.height * 2.0);
    let widest = rows.iter().map(|row| row_width(doc, row, zoom)).fold(0.0, f32::max);
    let mut column = Column::new()
        .spacing(GAP)
        .align_x(Alignment::Center)
        .width(content_width(doc.viewport.width, widest))
        .padding(Padding::from([MARGIN, MARGIN]));
    for (row, (top, height)) in rows.iter().zip(tops.iter().zip(&heights)) {
        if top + height < from || *top > to {
            column = column.push(Space::new().width(1).height(*height));
            continue;
        }
        let items = row.iter().map(|p| page(app, doc, *p, zoom));
        column = column.push(Row::with_children(items).spacing(4).align_y(Alignment::Start));
    }
    let list = scrollable(column)
        .id(PAGES_ID)
        .direction(scrollable::Direction::Both {
            vertical: scrollable::Scrollbar::new(),
            horizontal: scrollable::Scrollbar::new(),
        })
        .on_scroll(|viewport| Message::Read(Read::Scrolled(viewport.bounds(), viewport.absolute_offset())))
        .width(Fill)
        .height(Fill)
        .style(move |theme, status| {
            let mut style = scrollable::default(theme, status);
            style.container.background = Some(iced::Background::Color(paint.sunken_bg()));
            style
        });
    ui::context_area(list, |point| Message::Read(Read::Context(point)))
        .on_zoom(|by| Message::Read(Read::ZoomWheel(by)))
        .into()
}

pub(super) fn reflow(doc: &Doc) -> Element<'_, Message> {
    let page = paper(doc.memory.paper);
    let blocks = doc.opened.reflow.as_deref().unwrap_or_default();
    let size = f32::from(doc.percent().clamp(60, 240)) / 100.0 * 17.0;
    let mut column =
        Column::new().spacing(size * 0.8).max_width(640.0 * size / 17.0).padding(Padding::from([40.0, 48.0]));
    for block in blocks.iter().filter(|b| b.chapter == doc.page()) {
        let style = match block.kind {
            crate::doc::epub::Kind::Heading(level) => TextStyle {
                size_px: size * if level <= 1 { 1.6 } else { 1.25 },
                line_height_px: size * if level <= 1 { 2.0 } else { 1.6 },
                weight: 650,
                ..TextStyle::T2
            },
            _ => TextStyle { size_px: size, line_height_px: size * 1.6, ..TextStyle::BODY },
        };
        let mut words = ui::text(block.text.as_str(), style).color(page.ink);
        if matches!(block.kind, crate::doc::epub::Kind::Quote) {
            words = words.color(Color { a: 0.8, ..page.ink });
        }
        column = column.push(words);
    }
    let body = scrollable(container(column).center_x(Fill))
        .id(PAGES_ID)
        .height(Fill)
        .on_scroll(|viewport| Message::Read(Read::Reflowed(viewport.relative_offset().y)));
    container(body)
        .width(Fill)
        .height(Fill)
        .style(move |_| glide_sdk::glide_iced::style::rounded(page.face, 0.0))
        .into()
}
