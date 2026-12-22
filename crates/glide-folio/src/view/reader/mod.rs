mod anchored;
mod floats;
mod pages;

use glide_sdk::theme::{SP3, TextStyle};
use glide_sdk::widget::{self as ui, Size};
use glide_sdk::window::{self, Header, Side, side_corners};
use iced::widget::{Space, column, container, row, stack, text_input};
use iced::{Alignment, Element, Fill};

use self::anchored::{link_float, note_float, selection_float, signing_float};
use self::floats::{chip_float, damaged_float, find_float, ocr_float, popover, tools_float};
pub use self::pages::content_width;
use self::pages::{pages, reflow};
use super::PAGE_FIELD_ID;
use crate::app::{App, FindMsg, Form, Message, NoteMsg, Read, Show};
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::reader::{Doc, Tool, ZOOM_LEVELS};
use crate::store::{Layout, Zoom};

fn page_field<'a>(app: &'a App, doc: &'a Doc) -> Element<'a, Message> {
    let paint = app.paint;
    let shown = app
        .page_input
        .clone()
        .unwrap_or_else(|| doc.opened.labels.get(doc.page()).cloned().unwrap_or_else(|| (doc.page() + 1).to_string()));
    let field = text_input(app.t(Key::PageField), &shown)
        .id(PAGE_FIELD_ID)
        .on_input(|text| Message::Read(Read::PageInput(text)))
        .on_submit(Message::Read(Read::PageSubmit))
        .width(48)
        .align_x(Alignment::Center);
    row![
        container(ui::field(&paint, field)).width(48),
        ui::text(i18n::fill(app.t(Key::Of), &[("total", &doc.count().to_string())]), TextStyle::CAP)
            .color(paint.fg_2())
            .wrapping(ui::Wrapping::None)
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .into()
}

fn subtitle(app: &App, doc: &Doc) -> String {
    if doc.dirty() {
        return i18n::fill(app.t(Key::Changed), &[("n", &doc.new_notes().to_string())]);
    }
    if doc.form && !doc.opened.fields.is_empty() {
        let empty = doc.required_empty();
        return if empty > 0 {
            i18n::fill(app.t(Key::FormEmpty), &[("n", &empty.to_string())])
        } else {
            app.t(Key::FormReady).to_string()
        };
    }
    doc.opened
        .outline
        .iter()
        .rfind(|h| h.page.is_some_and(|p| p <= doc.page()))
        .map(|h| h.title.clone())
        .unwrap_or_default()
}

fn header<'a>(app: &'a App, doc: &'a Doc) -> Element<'a, Message> {
    let paint = app.paint;
    let back =
        ui::compact_button(&paint, app.t(Key::BackToLibrary), ui::Tone::Ghost, Some(Message::Read(Read::Library)));
    let back = row![ui::icon(Icon::Back, 16.0, paint.fg_2()), back].spacing(0).align_y(Alignment::Center);
    let side = ui::sized_icon_button(
        &paint,
        Icon::Sidebar,
        app.t(Key::SidePanel),
        Some(Message::Read(Read::ToggleSide)),
        doc.memory.side,
        Size::Medium,
    );
    let field = page_field(app, doc);
    let subtitle = subtitle(app, doc);
    let mut bar = Header::new(doc.name.clone())
        .subtitle((!subtitle.is_empty()).then_some(subtitle))
        .labels(app.t(Key::Maximize), app.t(Key::CloseWindow))
        .corners(side_corners(if doc.memory.side { Side::TopRight } else { Side::Top }, app.window.corner()))
        .leading(back)
        .leading(side)
        .trailing(field)
        .trailing(ui::tool_divider(&paint));
    if doc.memory.side {
        bar = bar.without_maximize();
    }
    let finding = doc.find.as_ref().is_some_and(|f| f.open);
    bar = bar
        .trailing(ui::sized_icon_button(
            &paint,
            Icon::Letters,
            app.t(Key::ReadingSettings),
            Some(Message::Read(Read::Popover(!doc.popover))),
            doc.popover,
            Size::Medium,
        ))
        .trailing(ui::sized_icon_button(
            &paint,
            Icon::Search,
            app.t(Key::Find),
            Some(Message::Find(if finding { FindMsg::Close } else { FindMsg::Open })),
            finding,
            Size::Medium,
        ))
        .trailing(ui::sized_icon_button(
            &paint,
            Icon::Pen,
            app.t(Key::Annotate),
            Some(Message::Note(NoteMsg::Tool(if doc.tool.is_some() { None } else { Some(Tool::Select) }))),
            doc.tool.is_some(),
            Size::Medium,
        ));
    if doc.form && doc.editable() {
        bar = bar.trailing(ui::compact_button(
            &paint,
            app.t(Key::AddSignature),
            ui::Tone::Neutral,
            Some(Message::Form(Form::Sign(None))),
        ));
    }
    if doc.form && doc.form_dirty() {
        bar = bar.trailing(ui::compact_button(
            &paint,
            app.t(Key::ClearForm),
            ui::Tone::Neutral,
            Some(Message::Form(Form::Clear)),
        ));
    }
    if (doc.dirty() || doc.form_dirty()) && doc.editable() {
        bar = bar.trailing(ui::compact_button(
            &paint,
            app.t(Key::Save),
            ui::Tone::Accent,
            Some(Message::Note(NoteMsg::Save)),
        ));
    }
    bar = bar.trailing(ui::sized_icon_button(
        &paint,
        Icon::More,
        app.t(Key::MoreActions),
        Some(Message::Show(Show::More)),
        false,
        Size::Medium,
    ));
    window::header(&paint, &app.window, bar, Message::Window, Message::Close, 120.0)
}

fn status_hint<'a>(app: &'a App, doc: &'a Doc) -> Vec<Element<'a, Message>> {
    let paint = app.paint;
    let fraction = (doc.page() + 1) as f32 / doc.count().max(1) as f32;
    let percent = (fraction * 100.0).round() as u32;
    if doc.placing.is_some() {
        vec![ui::text(app.t(Key::PlaceHint), TextStyle::CAP).color(paint.acc_text()).into()]
    } else if doc.tool.is_some() {
        let hint = match doc.tool {
            Some(Tool::Highlight) => Key::HintHighlight,
            Some(Tool::Underline) => Key::HintUnderline,
            Some(Tool::Strike) => Key::HintStrike,
            Some(Tool::Comment) => Key::HintComment,
            Some(Tool::Ink) => Key::HintInk,
            Some(Tool::Text) => Key::HintText,
            _ => Key::HintSelect,
        };
        vec![ui::text(app.t(hint), TextStyle::CAP).color(paint.fg_2()).into()]
    } else if doc.find.as_ref().is_some_and(|f| f.open) {
        vec![
            ui::reading_progress(&paint, fraction, i18n::fill(app.t(Key::Progress), &[("n", &percent.to_string())])),
            Space::new().width(SP3).into(),
            ui::text(app.t(Key::FindHint), TextStyle::CAP).color(paint.fg_2()).into(),
        ]
    } else if doc.form && !doc.opened.fields.is_empty() {
        vec![ui::text(app.t(Key::TabHint), TextStyle::CAP).color(paint.fg_2()).into()]
    } else {
        vec![ui::reading_progress(&paint, fraction, i18n::fill(app.t(Key::Progress), &[("n", &percent.to_string())]))]
    }
}

fn status<'a>(app: &'a App, doc: &'a Doc) -> Element<'a, Message> {
    let paint = app.paint;
    let left = status_hint(app, doc);
    let mut right: Vec<Element<'a, Message>> = Vec::new();
    if doc.tool.is_some() {
        right.push(
            ui::text(app.t(if doc.editable() { Key::NotesStored } else { Key::NotesInCopy }), TextStyle::CAP)
                .color(paint.fg_2())
                .into(),
        );
    } else if doc.form && !doc.opened.fields.is_empty() {
        right.push(ui::text(app.t(Key::NotDigital), TextStyle::CAP).color(paint.fg_2()).into());
    } else if !doc.reflow() {
        let layouts = [
            (Layout::Single, Icon::Single, app.t(Key::LayoutSingle)),
            (Layout::Continuous, Icon::Continuous, app.t(Key::LayoutContinuous)),
            (Layout::Spread, Icon::Spread, app.t(Key::LayoutSpread)),
        ];
        right.push(ui::icon_segmented(&paint, &layouts, doc.memory.layout, |l| Message::Read(Read::Layout(l))));
        right.push(ui::tool_divider(&paint));
        let fits = [
            (Zoom::FitHeight, Icon::FitHeight, app.t(Key::FitHeight)),
            (Zoom::FitWidth, Icon::FitWidth, app.t(Key::FitWidth)),
            (Zoom::Percent(100), Icon::Standard, app.t(Key::ActualSize)),
        ];
        right.push(ui::icon_segmented(&paint, &fits, doc.memory.zoom, |z| Message::Read(Read::Zoom(z))));
        right.push(ui::tool_divider(&paint));
    }
    let level = ZOOM_LEVELS.iter().enumerate().min_by_key(|(_, l)| l.abs_diff(doc.percent())).map_or(2, |(i, _)| i);
    right.push(ui::zoom_control(
        &paint,
        level,
        ZOOM_LEVELS.len(),
        |l| Message::Read(Read::ZoomLevel(l)),
        (app.t(Key::ZoomOut), app.t(Key::ZoomIn)),
    ));
    right.push(ui::tool_label(
        &paint,
        None,
        format!("{} %", doc.percent()),
        false,
        Some(Message::Show(Show::ZoomMenu)),
    ));
    let corners = side_corners(if doc.memory.side { Side::BottomRight } else { Side::Bottom }, app.window.corner());
    ui::status_bar(&paint, left, right, corners)
}

pub fn view<'a>(app: &'a App, doc: &'a Doc) -> Element<'a, Message> {
    let paint = app.paint;
    let corner = app.window.corner();
    let canvas = if doc.reflow() { reflow(doc) } else { pages(app, doc) };
    let mut layers = vec![canvas];
    for float in [
        find_float(app, doc),
        tools_float(app, doc),
        ocr_float(app, doc),
        damaged_float(app, doc),
        selection_float(app, doc),
        note_float(app, doc),
        link_float(app, doc),
        signing_float(app, doc),
        popover(app, doc),
        chip_float(app, doc),
    ]
    .into_iter()
    .flatten()
    {
        layers.push(float);
    }
    let body = container(stack(layers)).width(Fill).height(Fill);
    let main = column![header(app, doc), body, status(app, doc)];
    let main_corners = side_corners(if doc.memory.side { Side::Right } else { Side::Top }, corner);
    let main = ui::pane(paint.view_bg(), main_corners, main);
    if doc.memory.side {
        ui::pane(paint.win_bg(), corner, row![super::side::view(app, doc), ui::vertical_separator(&paint), main]).into()
    } else {
        ui::pane(paint.win_bg(), corner, main).into()
    }
}
