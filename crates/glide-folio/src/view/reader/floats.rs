use glide_sdk::theme::{SP1, SP2, SP3, TextStyle};
use glide_sdk::widget as ui;
use iced::widget::{Row, Space, column, container, row, text_input};
use iced::{Alignment, Color, Element, Fill, Padding};

use crate::app::{App, FindMsg, Message, NoteMsg, Read, Show};
use crate::doc::Hue;
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::reader::{Doc, Ocr, Scope, Tool};
use crate::store::{Layout, Paper};
use crate::view::{FIND_ID, hue_color, paper};

pub(super) fn find_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    let find = doc.find.as_ref().filter(|f| f.open)?;
    let paint = app.paint;
    let input = text_input(app.t(Key::Search), &find.query)
        .id(FIND_ID)
        .on_input(|q| Message::Find(FindMsg::Query(q)))
        .on_submit(Message::Find(FindMsg::Next));
    let status = if find.hits.is_empty() {
        if find.query.trim().chars().count() >= 2 && find.scanned >= doc.count() {
            app.t(Key::NoMatches).to_string()
        } else {
            String::new()
        }
    } else {
        i18n::fill(
            app.t(Key::MatchOf),
            &[("n", &(find.current + 1).to_string()), ("total", &find.hits.len().to_string())],
        )
    };
    let failed = find.hits.is_empty() && !status.is_empty();
    let bar = ui::find_bar(&paint, input)
        .status(status, failed)
        .toggle("Aa", app.t(Key::CaseSensitive), find.case, Message::Find(FindMsg::Case(!find.case)))
        .toggle("W", app.t(Key::WholeWord), find.whole, Message::Find(FindMsg::Whole(!find.whole)))
        .steps(
            (Message::Find(FindMsg::Previous), app.t(Key::PreviousMatch)),
            (Message::Find(FindMsg::Next), app.t(Key::NextMatch)),
        )
        .done(app.t(Key::CloseFind), Message::Find(FindMsg::Close))
        .extra(
            row![
                ui::chip(
                    &paint,
                    app.t(Key::ScopeText),
                    find.scope == Scope::Text,
                    Some(Message::Find(FindMsg::Scope(Scope::Text)))
                ),
                ui::chip(
                    &paint,
                    app.t(Key::ScopeNotes),
                    find.scope == Scope::Notes,
                    Some(Message::Find(FindMsg::Scope(Scope::Notes)))
                ),
            ]
            .spacing(6),
        )
        .floating(700.0);
    Some(container(bar).align_right(Fill).padding(Padding { top: 8.0, right: 16.0, bottom: 0.0, left: 0.0 }).into())
}

pub(super) fn tools_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    let tool = doc.tool?;
    let paint = app.paint;
    let tools = [
        (Tool::Select, Icon::Select, Key::ToolSelect),
        (Tool::Highlight, Icon::Highlight, Key::ToolHighlight),
        (Tool::Underline, Icon::Underline, Key::ToolUnderline),
        (Tool::Strike, Icon::Strike, Key::ToolStrike),
        (Tool::Comment, Icon::Comment, Key::ToolComment),
        (Tool::Ink, Icon::Ink, Key::ToolInk),
        (Tool::Text, Icon::TextBox, Key::ToolText),
    ];
    let mut bar = Row::new().spacing(2).align_y(Alignment::Center);
    for (value, glyph, key) in tools {
        bar = bar.push(ui::tool_button(
            &paint,
            glyph,
            app.t(key),
            tool == value,
            Some(Message::Note(NoteMsg::Tool(Some(value)))),
        ));
    }
    bar = bar.push(ui::tool_divider(&paint));
    let colors: Vec<(Hue, Color)> = Hue::ALL.iter().map(|h| (*h, hue_color(*h))).collect();
    bar = bar.push(
        container(ui::swatches(&paint, &colors, Some(doc.hue), |h| Message::Note(NoteMsg::Hue(h))))
            .padding(Padding::from([0.0, SP1])),
    );
    bar = bar.push(ui::tool_divider(&paint));
    bar = bar.push(ui::tool_button(
        &paint,
        Icon::Undo,
        app.t(Key::Undo),
        false,
        (!doc.undo.is_empty()).then_some(Message::Note(NoteMsg::Undo)),
    ));
    bar = bar.push(ui::tool_label(&paint, None, app.t(Key::Done), false, Some(Message::Note(NoteMsg::Tool(None)))));
    Some(container(ui::floating(&paint, bar, 4)).center_x(Fill).padding(Padding { top: 12.0, ..Padding::ZERO }).into())
}

pub(super) fn popover<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    if !doc.popover {
        return None;
    }
    let paint = app.paint;
    let papers = [
        (Paper::White, app.t(Key::PaperWhite), paper(Paper::White)),
        (Paper::Sepia, app.t(Key::PaperSepia), paper(Paper::Sepia)),
        (Paper::Night, app.t(Key::PaperNight), paper(Paper::Night)),
    ];
    let micro = |key: Key| ui::text(app.t(key), TextStyle::MICRO).color(paint.fg_2());
    let switch = |label: Key, hint: Option<Key>, on: bool, message: fn(bool) -> Read| -> Element<'a, Message> {
        let mut words = column![ui::text(app.t(label), TextStyle::CALL)];
        if let Some(hint) = hint {
            words = words.push(ui::text(app.t(hint), TextStyle::CAP).color(paint.fg_2()));
        }
        row![
            words.width(Fill),
            ui::sized_switch(&paint, on, ui::SwitchSize::Bar, Some(move |v| Message::Read(message(v))))
        ]
        .align_y(Alignment::Center)
        .spacing(SP3)
        .into()
    };
    let layouts = [
        (Layout::Single, app.t(Key::One)),
        (Layout::Continuous, app.t(Key::Continuous)),
        (Layout::Spread, app.t(Key::Spread)),
    ];
    let content = column![
        micro(Key::PageColour),
        ui::paper_picker(&paint, &papers, doc.memory.paper, |p| Message::Read(Read::Paper(p))),
        switch(Key::KeepImages, Some(Key::KeepImagesHint), doc.memory.keep_images, Read::KeepImages),
        ui::separator(&paint),
        micro(Key::LayoutHeading),
        ui::segmented_fill(&paint, &layouts, doc.memory.layout, |l| Message::Read(Read::Layout(l))),
        switch(Key::CoverAlone, None, doc.memory.cover_alone, Read::CoverAlone),
        switch(Key::CropMargins, Some(Key::CropMarginsHint), doc.memory.crop, Read::Crop),
        switch(Key::RightToLeft, None, doc.memory.rtl, Read::Rtl),
        ui::text(app.t(Key::RememberedHere), TextStyle::CAP).color(paint.fg_2()),
    ]
    .spacing(SP3)
    .width(288);
    Some(
        container(ui::floating(&paint, content, 16))
            .align_right(Fill)
            .padding(Padding { top: 6.0, right: 132.0, bottom: 0.0, left: 0.0 })
            .into(),
    )
}

pub(super) fn chip_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    let (page, _) = doc.back_chip?;
    let paint = app.paint;
    let chip = ui::floating(
        &paint,
        ui::tool_label(
            &paint,
            Some(ui::icon(Icon::Back, 16.0, paint.fg_2())),
            i18n::fill(app.t(Key::BackTo), &[("n", &(page + 1).to_string())]),
            false,
            Some(Message::Read(Read::Back)),
        ),
        2,
    );
    Some(container(chip).align_bottom(Fill).padding(Padding { top: 0.0, right: 0.0, bottom: 16.0, left: 16.0 }).into())
}

pub(super) fn ocr_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    let paint = app.paint;
    let card: Element<'a, Message> = match &doc.ocr {
        Ocr::Offer => {
            let body = column![
                ui::text(app.t(Key::NoText), TextStyle::HEAD),
                ui::text(i18n::fill(app.t(Key::NoTextBody), &[("n", &doc.count().to_string())]), TextStyle::CALL)
                    .color(paint.fg_2()),
                row![
                    ui::compact_button(&paint, app.t(Key::Recognise), ui::Tone::Accent, Some(Message::Show(Show::Ocr))),
                    ui::text(app.t(Key::Languages), TextStyle::CAP).color(paint.fg_2()),
                    Space::new().width(Fill),
                    ui::compact_button(
                        &paint,
                        app.t(Key::NotNow),
                        ui::Tone::Ghost,
                        Some(Message::Show(Show::OcrDismiss))
                    ),
                ]
                .spacing(SP2)
                .align_y(Alignment::Center),
            ]
            .spacing(SP2);
            row![ui::inked_tile(Icon::Scan, paint.acc_soft(), paint.acc_text(), 30.0), body]
                .spacing(SP3)
                .width(560)
                .into()
        }
        Ocr::Running { done, total, .. } => column![
            row![
                ui::text(app.t(Key::Recognising), TextStyle::HEAD).width(Fill),
                ui::text(format!("{done} / {total}"), TextStyle::NUM).color(paint.fg_2()),
                ui::compact_button(&paint, app.t(Key::Stop), ui::Tone::Ghost, Some(Message::Show(Show::OcrDismiss))),
            ]
            .spacing(SP2)
            .align_y(Alignment::Center),
            ui::progress(&paint, Some(*done as f32 / (*total).max(1) as f32)),
            ui::text(app.t(Key::KeepReading), TextStyle::CAP).color(paint.fg_2()),
        ]
        .spacing(SP2)
        .width(420)
        .into(),
        _ => return None,
    };
    Some(
        container(ui::floating(&paint, card, 14)).center_x(Fill).padding(Padding { top: 16.0, ..Padding::ZERO }).into(),
    )
}

pub(super) fn damaged_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    if doc.opened.broken.is_empty() || doc.opened.format != crate::doc::Format::Pdf {
        return None;
    }
    let paint = app.paint;
    let read = doc.count() - doc.opened.broken.len();
    let body = column![
        ui::text(app.t(Key::Damaged), TextStyle::HEAD),
        ui::text(
            i18n::fill(app.t(Key::DamagedBody), &[("n", &read.to_string()), ("total", &doc.count().to_string())]),
            TextStyle::CALL
        )
        .color(paint.fg_2()),
    ]
    .spacing(2)
    .width(Fill);
    let card = row![
        ui::inked_tile(Icon::Warning, paint.warn_soft(), paint.warn(), 30.0),
        body,
        ui::compact_button(
            &paint,
            format!("{}…", app.t(Key::SaveCopy).trim_end_matches('…')),
            ui::Tone::Neutral,
            Some(Message::Show(Show::Recover))
        )
    ]
    .spacing(SP3)
    .align_y(Alignment::Center)
    .width(600);
    Some(
        container(ui::floating(&paint, card, Padding::from([12.0, 14.0])))
            .center_x(Fill)
            .padding(Padding { top: 16.0, ..Padding::ZERO })
            .into(),
    )
}
