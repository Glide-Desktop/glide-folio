use glide_sdk::theme::{SP2, SP3, TextStyle};
use glide_sdk::widget as ui;
use iced::widget::{Space, column, container, row, stack, text_input};
use iced::{Alignment, Element, Fill, Vector};

use super::pages::{at, page_origin};
use crate::app::{App, Form, Message, NoteMsg, Read};
use crate::doc::Mark;
use crate::i18n::{self, Key};
use crate::icons::Icon;
use crate::reader::{Doc, Hover, Tool};
use crate::view::{DRAFT_ID, hue_color};

fn place<'a>(content: impl Into<Element<'a, Message>>, x: f32, y: f32) -> Element<'a, Message> {
    at(content, x.max(0.0), y.max(0.0))
}

pub(super) fn selection_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    if doc.tool.is_some_and(|t| t != Tool::Select) {
        return None;
    }
    let selection = doc.selection.as_ref()?;
    let text = doc.texts.get(&selection.page)?;
    let first = crate::doc::text::line_rects(text, &selection.words).into_iter().next()?;
    let paint = app.paint;
    let zoom = doc.zoom();
    let (x, y) = page_origin(doc, selection.page);
    let dot = container(Space::new())
        .width(12)
        .height(12)
        .style(move |_| glide_sdk::glide_iced::style::rounded(hue_color(doc.hue), 6.0));
    let bar = row![
        ui::tool_label(
            &paint,
            Some(dot.into()),
            app.t(Key::ToolHighlight),
            false,
            Some(Message::Note(NoteMsg::Mark(Mark::Highlight)))
        ),
        ui::tool_label(
            &paint,
            Some(ui::icon(Icon::Underline, 16.0, paint.fg_2())),
            app.t(Key::ToolUnderline),
            false,
            Some(Message::Note(NoteMsg::Mark(Mark::Underline)))
        ),
        ui::tool_label(
            &paint,
            Some(ui::icon(Icon::Comment, 16.0, paint.fg_2())),
            app.t(Key::ToolComment),
            false,
            Some(Message::Note(NoteMsg::Comment))
        ),
        ui::tool_divider(&paint),
        ui::tool_button(&paint, Icon::Copy, app.t(Key::Copy), false, Some(Message::Note(NoteMsg::CopySelection))),
        ui::tool_button(&paint, Icon::Search, app.t(Key::Find), false, Some(Message::Note(NoteMsg::FindSelection))),
    ]
    .spacing(2)
    .align_y(Alignment::Center);
    let float = glide_sdk::anim::animate(1.0, glide_sdk::anim::Speed::SLIDE, move |_| ui::floating(&paint, bar, 4))
        .from(0.0)
        .offset(|v| Vector::new(0.0, 6.0 * (1.0 - v)));
    let left = (x + first.x * zoom).min(doc.viewport.width - 470.0).max(8.0);
    Some(place(float, left, y + first.y * zoom - 46.0))
}

pub(super) fn note_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    let id = doc.draft.as_ref().map(|(id, _)| *id).or(doc.focus)?;
    let note = doc.notes.iter().find(|n| n.id == id)?;
    let paint = app.paint;
    let zoom = doc.zoom();
    let (x, y) = page_origin(doc, note.page);
    let anchor = note.rects.first().copied().unwrap_or_default();
    let when = if doc.saved.iter().any(|s| s.id == id) {
        i18n::date(app.lang, &note.modified, true)
    } else {
        app.t(Key::JustNow).to_string()
    };
    let author = if note.author.is_empty() { app.t(Key::You).to_string() } else { note.author.clone() };
    let (body, actions): (Element<'a, Message>, Vec<Element<'a, Message>>) = match &doc.draft {
        Some((_, draft)) => (
            text_input(app.t(Key::CommentPlaceholder), draft)
                .id(DRAFT_ID)
                .on_input(|t| Message::Note(NoteMsg::Draft(t)))
                .on_submit(Message::Note(NoteMsg::DraftSave))
                .into(),
            vec![
                ui::compact_button(&paint, app.t(Key::Save), ui::Tone::Accent, Some(Message::Note(NoteMsg::DraftSave))),
                ui::compact_button(
                    &paint,
                    app.t(Key::Cancel),
                    ui::Tone::Ghost,
                    Some(Message::Note(NoteMsg::DraftCancel)),
                ),
            ],
        ),
        None => (
            ui::text(if note.comment.is_empty() { note.quote.clone() } else { note.comment.clone() }, TextStyle::CALL)
                .into(),
            vec![
                ui::compact_button(&paint, app.t(Key::Edit), ui::Tone::Neutral, Some(Message::Note(NoteMsg::Edit(id)))),
                ui::compact_button(
                    &paint,
                    app.t(Key::Remove),
                    ui::Tone::Ghost,
                    Some(Message::Note(NoteMsg::Remove(id))),
                ),
            ],
        ),
    };
    if doc.draft.is_none() && note.comment.is_empty() && note.mark != Mark::Comment {
        return None;
    }
    let card = ui::note_card(&paint, &author, &when, body, actions);
    let left = (x + (anchor.x + anchor.w) * zoom + 12.0).min(doc.viewport.width - 280.0);
    Some(place(card, left, y + anchor.y * zoom - 8.0))
}

pub(super) fn link_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    let Some(Hover::Link(page, index)) = doc.hover.clone() else {
        return None;
    };
    let link = doc.links.get(&page)?.get(index)?;
    let paint = app.paint;
    let zoom = doc.zoom();
    let (x, y) = page_origin(doc, page);
    let (left, top) = (x + link.rect.x * zoom, y + (link.rect.y + link.rect.h) * zoom + 6.0);
    let card: Element<'a, Message> = match &link.target {
        crate::doc::Target::Page(to) => {
            let title = doc
                .opened
                .outline
                .iter()
                .rfind(|h| h.page.is_some_and(|p| p <= *to))
                .map(|h| h.title.clone())
                .unwrap_or_default();
            let size = doc.size(*to);
            ui::link_preview(
                &paint,
                doc.thumbs.get(to).cloned(),
                size.h / size.w.max(1.0),
                title,
                i18n::fill(app.t(Key::PageNumber), &[("n", &(to + 1).to_string())]),
                app.t(Key::LinkHint),
            )
        }
        crate::doc::Target::Uri(uri) => {
            let address = uri.trim_start_matches("https://").trim_start_matches("http://").to_string();
            ui::external_link(
                &paint,
                &address,
                app.t(Key::ExternalLink),
                (app.t(Key::Open), Message::Read(Read::Follow(link.target.clone()))),
                (app.t(Key::CopyAddress), Message::Copy(uri.clone())),
            )
        }
    };
    Some(place(card, left, top))
}

pub(super) fn signing_float<'a>(app: &'a App, doc: &'a Doc) -> Option<Element<'a, Message>> {
    let signing = doc.signing.as_ref()?;
    let paint = app.paint;
    let zoom = doc.zoom();
    let content = column![
        ui::text(app.t(Key::YourSignature), TextStyle::HEAD),
        stack![
            ui::signature_pad(&paint, signing.strokes.clone(), 120.0, |stroke| Message::Form(Form::Stroke(stroke))),
            container(ui::compact_button(&paint, app.t(Key::Erase), ui::Tone::Ghost, Some(Message::Form(Form::Erase))))
                .align_right(Fill)
                .padding(6),
        ],
        row![
            Space::new().width(Fill),
            ui::compact_button(&paint, app.t(Key::Cancel), ui::Tone::Neutral, Some(Message::Form(Form::SignCancel))),
            ui::compact_button(
                &paint,
                app.t(Key::PlaceSignature),
                ui::Tone::Accent,
                (!signing.strokes.is_empty()).then_some(Message::Form(Form::Place))
            ),
        ]
        .spacing(SP2),
    ]
    .spacing(SP3)
    .width(crate::view::SIGNATURE_PAD.0);
    let card = crate::view::SIGNATURE_PAD.0 + 28.0 + 16.0;
    let tall = crate::view::SIGNATURE_PAD.1 + 132.0;
    let field = signing.field.and_then(|index| doc.opened.fields.get(index));
    let (left, top) = match field {
        Some(field) => {
            let (x, y) = page_origin(doc, field.page);
            let right = x + (field.rect.x + field.rect.w) * zoom + 16.0;
            let left = if right + card <= doc.viewport.width { right } else { x + field.rect.x * zoom - card };
            (left, y + field.rect.y * zoom - 120.0)
        }
        None => ((doc.viewport.width - card) / 2.0, doc.viewport.height * 0.18),
    };
    let left = left.min(doc.viewport.width - card - 8.0).max(8.0);
    let top = top.min(doc.viewport.height - tall - 8.0).max(8.0);
    Some(place(ui::floating(&paint, content, 14), left, top))
}
