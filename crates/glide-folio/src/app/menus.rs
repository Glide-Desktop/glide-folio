use glide_sdk::{Item, Menu};

use super::{App, FindMsg, Form, Lib, Message, NoteMsg, Org, Read, Screen, Show};
use crate::doc::Mark;
use crate::i18n::{Key, fill};
use crate::icons::Icon;
use crate::reader::{Doc, Tool, ZOOM_LEVELS};
use crate::store::{Layout, Paper, Zoom};

fn glyph(item: Item<Message>, icon: Icon) -> Item<Message> {
    item.glyph(icon.handle())
}

impl App {
    #[must_use]
    pub fn menus(&self) -> Vec<Menu<Message>> {
        vec![self.file_menu(), self.edit_menu(), self.view_menu(), self.go_menu(), self.notes_menu(), self.help_menu()]
    }

    fn reading(&self) -> bool {
        self.doc.is_some() && matches!(self.screen, Screen::Reading)
    }

    fn file_menu(&self) -> Menu<Message> {
        let doc = self.doc.as_ref();
        let reading = self.reading();
        Menu::new(
            self.t(Key::FileMenu),
            vec![
                Item::action(self.t(Key::OpenFile), Message::Library(Lib::OpenDialog)).shortcut("Ctrl+O"),
                Item::action(self.t(Key::Save), Message::Note(NoteMsg::Save))
                    .shortcut("Ctrl+S")
                    .enabled(doc.is_some_and(|d| (d.dirty() || d.form_dirty()) && d.editable())),
                Item::action(self.t(Key::SaveCopy), Message::Show(Show::SaveCopy))
                    .shortcut("Ctrl+Shift+S")
                    .enabled(reading),
                Item::action(self.t(Key::Print), Message::Show(Show::Print)).shortcut("Ctrl+P").enabled(reading),
                Item::separator(),
                Item::action(self.t(Key::Properties), Message::Show(Show::Properties(true)))
                    .shortcut("Alt+Enter")
                    .enabled(reading),
                Item::action(self.t(Key::ShowInFiles), Message::Show(Show::Reveal)).enabled(reading),
                Item::separator(),
                Item::action(self.t(Key::BackToLibrary), Message::Read(Read::Library))
                    .shortcut("Ctrl+W")
                    .enabled(reading),
                Item::action(self.t(Key::Quit), Message::Close).shortcut("Ctrl+Q"),
            ],
        )
    }

    fn edit_menu(&self) -> Menu<Message> {
        let doc = self.doc.as_ref();
        let reading = self.reading();
        Menu::new(
            self.t(Key::EditMenu),
            vec![
                Item::action(self.t(Key::Undo), Message::Note(NoteMsg::Undo))
                    .shortcut("Ctrl+Z")
                    .enabled(doc.is_some_and(|d| !d.undo.is_empty())),
                Item::separator(),
                Item::action(self.t(Key::Copy), Message::Note(NoteMsg::CopySelection))
                    .shortcut("Ctrl+C")
                    .enabled(doc.is_some_and(|d| d.selection.is_some())),
                Item::action(self.t(Key::Find), Message::Find(FindMsg::Open)).shortcut("Ctrl+F").enabled(reading),
                Item::action(self.t(Key::NextMatch), Message::Find(FindMsg::Next)).enabled(reading),
                Item::action(self.t(Key::PreviousMatch), Message::Find(FindMsg::Previous)).enabled(reading),
            ],
        )
    }

    fn view_menu(&self) -> Menu<Message> {
        let doc = self.doc.as_ref();
        let reading = self.reading();
        let bare = doc.is_some_and(|d| d.bare);
        Menu::new(
            self.t(Key::ViewMenu),
            vec![
                Item::action(self.t(Key::SidePanel), Message::Read(Read::ToggleSide))
                    .shortcut("F9")
                    .enabled(reading)
                    .checked(doc.is_some_and(|d| d.memory.side)),
                Item::separator(),
                Item::action(self.t(Key::ZoomIn), Message::Read(Read::ZoomBy(1))).shortcut("Ctrl+=").enabled(reading),
                Item::action(self.t(Key::ZoomOut), Message::Read(Read::ZoomBy(-1))).shortcut("Ctrl+-").enabled(reading),
                Item::action(self.t(Key::FitWidth), Message::Read(Read::Zoom(Zoom::FitWidth)))
                    .shortcut("Ctrl+2")
                    .enabled(reading),
                Item::action(self.t(Key::FitHeight), Message::Read(Read::Zoom(Zoom::FitHeight)))
                    .shortcut("Ctrl+3")
                    .enabled(reading),
                Item::action(self.t(Key::FitPage), Message::Read(Read::Zoom(Zoom::FitPage)))
                    .shortcut("Ctrl+0")
                    .enabled(reading),
                Item::action(self.t(Key::ActualSize), Message::Read(Read::Zoom(Zoom::Percent(100))))
                    .shortcut("Ctrl+1")
                    .enabled(reading),
                Item::separator(),
                Item::action(self.t(Key::LayoutSingle), Message::Read(Read::Layout(Layout::Single))).enabled(reading),
                Item::action(self.t(Key::LayoutContinuous), Message::Read(Read::Layout(Layout::Continuous)))
                    .enabled(reading),
                Item::action(self.t(Key::LayoutSpread), Message::Read(Read::Layout(Layout::Spread))).enabled(reading),
                Item::separator(),
                Item::action(self.t(Key::Presentation), Message::Show(Show::Present)).shortcut("F5").enabled(reading),
                Item::action(self.t(Key::Fullscreen), Message::Show(Show::Bare(!bare)))
                    .shortcut("F11")
                    .enabled(reading),
            ],
        )
    }

    fn go_menu(&self) -> Menu<Message> {
        let doc = self.doc.as_ref();
        let reading = self.reading();
        Menu::new(
            self.t(Key::GoMenu),
            vec![
                Item::action(self.t(Key::FirstPage), Message::Read(Read::Go(0))).enabled(reading),
                Item::action(self.t(Key::PreviousPage), Message::Read(Read::Step(-1))).enabled(reading),
                Item::action(self.t(Key::NextPage), Message::Read(Read::Step(1))).enabled(reading),
                Item::action(self.t(Key::LastPage), Message::Read(Read::Go(usize::MAX))).enabled(reading),
                Item::separator(),
                Item::action(self.t(Key::Back), Message::Read(Read::Back))
                    .shortcut("Alt+Left")
                    .enabled(doc.is_some_and(|d| !d.history.is_empty())),
                Item::action(self.t(Key::Forward), Message::Read(Read::Forward))
                    .shortcut("Alt+Right")
                    .enabled(doc.is_some_and(|d| !d.future.is_empty())),
                Item::separator(),
                Item::action(self.t(Key::AddBookmark), Message::Note(NoteMsg::Bookmark))
                    .shortcut("Ctrl+D")
                    .enabled(reading),
            ],
        )
    }

    fn notes_menu(&self) -> Menu<Message> {
        let doc = self.doc.as_ref();
        let editable = doc.is_some_and(Doc::editable);
        let reading = self.reading();
        Menu::new(
            self.t(Key::NotesMenu),
            vec![
                Item::action(self.t(Key::ToolHighlight), Message::Note(NoteMsg::Tool(Some(Tool::Highlight))))
                    .enabled(reading),
                Item::action(self.t(Key::ToolUnderline), Message::Note(NoteMsg::Tool(Some(Tool::Underline))))
                    .enabled(reading),
                Item::action(self.t(Key::ToolComment), Message::Note(NoteMsg::Tool(Some(Tool::Comment))))
                    .enabled(reading),
                Item::separator(),
                Item::action(self.t(Key::ExportMarkdown), Message::Note(NoteMsg::Export))
                    .enabled(doc.is_some_and(|d| !d.notes.is_empty())),
                Item::action(self.t(Key::Organise), Message::Org(Org::Start)).enabled(reading && editable),
                Item::action(self.t(Key::FillSign), Message::Form(Form::Mode(true))).enabled(reading && editable),
            ],
        )
    }

    fn help_menu(&self) -> Menu<Message> {
        Menu::new(
            self.t(Key::HelpMenu),
            vec![Item::action(self.t(Key::Shortcuts), Message::Show(Show::Shortcuts)).shortcut("F1")],
        )
    }

    #[must_use]
    pub fn more_menu(&self) -> Vec<Item<Message>> {
        let Some(doc) = self.doc.as_ref() else {
            return Vec::new();
        };
        let paper = doc.memory.paper;
        let editable = doc.editable();
        let has_text = doc.has_text();
        let mut recognise = glyph(Item::action(self.t(Key::Recognise), Message::Show(Show::Ocr)), Icon::Scan)
            .enabled(!has_text && !doc.reflow());
        if has_text {
            recognise = recognise.shortcut(self.t(Key::HasText));
        }
        vec![
            Item::heading(self.t(Key::ViewHeading)),
            glyph(Item::action(self.t(Key::PaperWhite), Message::Read(Read::Paper(Paper::White))), Icon::Paper)
                .checked(paper == Paper::White),
            glyph(Item::action(self.t(Key::PaperSepia), Message::Read(Read::Paper(Paper::Sepia))), Icon::Paper)
                .checked(paper == Paper::Sepia),
            glyph(Item::action(self.t(Key::PaperNight), Message::Read(Read::Paper(Paper::Night))), Icon::Paper)
                .checked(paper == Paper::Night),
            glyph(Item::action(self.t(Key::Presentation), Message::Show(Show::Present)), Icon::Screen).shortcut("F5"),
            glyph(Item::action(self.t(Key::Fullscreen), Message::Show(Show::Bare(!doc.bare))), Icon::Fullscreen)
                .shortcut("F11"),
            Item::separator(),
            Item::heading(self.t(Key::DocumentHeading)),
            glyph(Item::action(self.t(Key::Print), Message::Show(Show::Print)), Icon::Print).shortcut("Ctrl+P"),
            glyph(Item::action(self.t(Key::SaveCopy), Message::Show(Show::SaveCopy)), Icon::Save)
                .shortcut("Ctrl+Shift+S"),
            glyph(Item::action(self.t(Key::Organise), Message::Org(Org::Start)), Icon::Pages).enabled(editable),
            glyph(Item::action(self.t(Key::FillSign), Message::Form(Form::Mode(true))), Icon::Sign).enabled(editable),
            recognise,
            glyph(Item::action(self.t(Key::Properties), Message::Show(Show::Properties(true))), Icon::Info)
                .shortcut("Alt+Enter"),
            Item::separator(),
            glyph(Item::action(self.t(Key::ShowInFiles), Message::Show(Show::Reveal)), Icon::Folder),
            glyph(Item::action(self.t(Key::OpenWith), Message::Show(Show::OpenWith)), Icon::External),
            glyph(Item::action(self.t(Key::Shortcuts), Message::Show(Show::Shortcuts)), Icon::Keyboard).shortcut("F1"),
        ]
    }

    #[must_use]
    pub fn zoom_menu(&self) -> Vec<Item<Message>> {
        let Some(doc) = self.doc.as_ref() else {
            return Vec::new();
        };
        let zoom = doc.memory.zoom;
        let mut items = vec![
            glyph(Item::action(self.t(Key::FitWidth), Message::Read(Read::Zoom(Zoom::FitWidth))), Icon::FitWidth)
                .checked(zoom == Zoom::FitWidth)
                .shortcut("Ctrl+2"),
            glyph(Item::action(self.t(Key::FitHeight), Message::Read(Read::Zoom(Zoom::FitHeight))), Icon::FitHeight)
                .checked(zoom == Zoom::FitHeight)
                .shortcut("Ctrl+3"),
            glyph(Item::action(self.t(Key::FitPage), Message::Read(Read::Zoom(Zoom::FitPage))), Icon::FitPage)
                .checked(zoom == Zoom::FitPage)
                .shortcut("Ctrl+0"),
            glyph(Item::action(self.t(Key::ActualSize), Message::Read(Read::Zoom(Zoom::Percent(100)))), Icon::Standard)
                .checked(zoom == Zoom::Percent(100))
                .shortcut("Ctrl+1"),
            Item::separator(),
        ];
        for (index, level) in ZOOM_LEVELS.iter().enumerate() {
            items.push(
                glyph(Item::action(format!("{level} %"), Message::Read(Read::ZoomLevel(index))), Icon::Actual)
                    .checked(zoom == Zoom::Percent(*level)),
            );
        }
        items
    }

    #[must_use]
    pub fn page_menu(&self) -> Vec<Item<Message>> {
        let Some(doc) = self.doc.as_ref() else {
            return Vec::new();
        };
        let page = doc.page() + 1;
        let bookmark = glyph(
            Item::action(
                fill(self.t(Key::BookmarkPage), &[("n", &page.to_string())]),
                Message::Note(NoteMsg::Bookmark),
            ),
            Icon::Bookmark,
        )
        .shortcut("Ctrl+D");
        let Some(selection) = doc.selection.as_ref() else {
            return vec![
                glyph(Item::action(self.t(Key::Find), Message::Find(FindMsg::Open)), Icon::Search).shortcut("Ctrl+F"),
                bookmark,
                Item::separator(),
                glyph(Item::action(self.t(Key::Properties), Message::Show(Show::Properties(true))), Icon::Info)
                    .shortcut("Alt+Enter"),
            ];
        };
        let quote =
            doc.texts.get(&selection.page).map(|t| crate::doc::text::quote(t, &selection.words)).unwrap_or_default();
        let short: String = quote.chars().take(24).collect();
        let swatches = crate::doc::Hue::ALL
            .iter()
            .map(|hue| glide_sdk::menu::Swatch {
                label: self.hue_name(*hue).to_string(),
                color: crate::view::hue_color(*hue),
                on: *hue == doc.hue,
                message: Message::Note(NoteMsg::Hue(*hue)),
            })
            .collect();
        vec![
            glyph(Item::action(self.t(Key::Copy), Message::Note(NoteMsg::CopySelection)), Icon::Copy)
                .shortcut("Ctrl+C"),
            Item::submenu(
                self.t(Key::ToolHighlight),
                vec![
                    Item::heading(self.t(Key::Colour)),
                    Item::swatches(swatches),
                    Item::separator(),
                    glyph(
                        Item::action(self.t(Key::ToolHighlight), Message::Note(NoteMsg::Mark(Mark::Highlight))),
                        Icon::Highlight,
                    ),
                    glyph(
                        Item::action(self.t(Key::HighlightAndComment), Message::Note(NoteMsg::Comment)),
                        Icon::Comment,
                    ),
                ],
            )
            .glyph(Icon::Highlight.handle()),
            glyph(
                Item::action(self.t(Key::ToolUnderline), Message::Note(NoteMsg::Mark(Mark::Underline))),
                Icon::Underline,
            ),
            glyph(Item::action(self.t(Key::ToolStrike), Message::Note(NoteMsg::Mark(Mark::Strike))), Icon::Strike),
            glyph(
                Item::action(format!("{}…", self.t(Key::ToolComment)), Message::Note(NoteMsg::Comment)),
                Icon::Comment,
            ),
            Item::separator(),
            glyph(
                Item::action(
                    fill(self.t(Key::FindSelection), &[("text", &short)]),
                    Message::Note(NoteMsg::FindSelection),
                ),
                Icon::Search,
            ),
            glyph(Item::action(self.t(Key::SearchWeb), Message::Note(NoteMsg::WebSearch)), Icon::Globe),
            Item::separator(),
            bookmark,
        ]
    }
}
