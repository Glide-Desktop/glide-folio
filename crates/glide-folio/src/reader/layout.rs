use std::ops::Range;

use glide_sdk::widget::THUMB_WIDTH;
use iced::widget::image::Handle;

use super::{Doc, GAP, Hover, MARGIN, STEPS, TILE_BYTES, TILE_LIMIT};
use crate::doc::{Size, Target};
use crate::store::{Layout, Paper, Tab, Zoom};

pub const THUMB_GAP: f32 = 14.0;
const THUMB_FRAME: f32 = 24.0;
const ORGANIZER_CELL: f32 = 120.0 * 116.0;

fn bytes(handle: &Handle) -> usize {
    if let Handle::Rgba { pixels, .. } = handle { pixels.len() } else { 0 }
}

impl Doc {
    #[must_use]
    pub fn size(&self, page: usize) -> Size {
        let size = self.opened.pages.get(page).copied().unwrap_or(Size { w: 612.0, h: 792.0 });
        if self.memory.crop { Size { w: size.w * 0.86, h: size.h * 0.9 } } else { size }
    }

    #[must_use]
    pub fn widest(&self) -> Size {
        self.opened.pages.iter().fold(Size { w: 1.0, h: 1.0 }, |acc, s| Size { w: acc.w.max(s.w), h: acc.h.max(s.h) })
    }

    #[must_use]
    pub fn zoom(&self) -> f32 {
        if self.reflow() {
            return match self.memory.zoom {
                Zoom::Percent(percent) => f32::from(percent) / 100.0,
                _ => 1.0,
            };
        }
        let widest = self.widest();
        let columns = if self.memory.layout == Layout::Spread { 2.0 } else { 1.0 };
        let width = (self.viewport.width - 2.0 * MARGIN - (columns - 1.0) * 4.0).max(100.0);
        let height = (self.viewport.height - 2.0 * MARGIN).max(100.0);
        match self.memory.zoom {
            Zoom::FitWidth => (width / (widest.w * columns)).clamp(0.1, 8.0),
            Zoom::FitPage => (width / (widest.w * columns)).min(height / widest.h).clamp(0.1, 8.0),
            Zoom::FitHeight => (height / widest.h).clamp(0.1, 8.0),
            Zoom::Percent(percent) => f32::from(percent) / 100.0,
        }
    }

    #[must_use]
    pub fn percent(&self) -> u16 {
        (self.zoom() * 100.0).round() as u16
    }

    #[must_use]
    pub fn step_for(zoom: f32, dpr: f32) -> usize {
        let wanted = zoom * dpr;
        STEPS.iter().position(|step| *step >= wanted - 0.01).unwrap_or(STEPS.len() - 1)
    }

    #[must_use]
    pub fn rows(&self) -> Vec<Vec<usize>> {
        let count = self.count();
        match self.memory.layout {
            Layout::Single => vec![vec![self.page()]],
            Layout::Continuous => (0..count).map(|p| vec![p]).collect(),
            Layout::Spread => {
                let mut rows = Vec::new();
                let mut page = 0;
                if self.memory.cover_alone && count > 0 {
                    rows.push(vec![0]);
                    page = 1;
                }
                while page < count {
                    let mut row = vec![page];
                    if page + 1 < count {
                        row.push(page + 1);
                    }
                    if self.memory.rtl {
                        row.reverse();
                    }
                    rows.push(row);
                    page += 2;
                }
                rows
            }
        }
    }

    #[must_use]
    pub fn row_heights(&self, rows: &[Vec<usize>]) -> Vec<f32> {
        let zoom = self.zoom();
        rows.iter().map(|row| row.iter().map(|p| self.size(*p).h * zoom).fold(0.0, f32::max)).collect()
    }

    #[must_use]
    pub fn row_tops(heights: &[f32]) -> Vec<f32> {
        let mut y = MARGIN;
        heights
            .iter()
            .map(|h| {
                let top = y;
                y += h + GAP;
                top
            })
            .collect()
    }

    #[must_use]
    pub fn row_of(rows: &[Vec<usize>], page: usize) -> usize {
        rows.iter().position(|row| row.contains(&page)).unwrap_or(0)
    }

    #[must_use]
    pub fn top_of(&self, page: usize) -> f32 {
        let rows = self.rows();
        Self::row_tops(&self.row_heights(&rows)).get(Self::row_of(&rows, page)).copied().unwrap_or(0.0)
    }

    #[must_use]
    pub fn page_at_centre(&self) -> usize {
        if self.memory.layout == Layout::Single {
            return self.page();
        }
        let centre = self.scroll + self.viewport.height / 2.0;
        let rows = self.rows();
        let heights = self.row_heights(&rows);
        let tops = Self::row_tops(&heights);
        let row = tops
            .iter()
            .zip(&heights)
            .position(|(top, h)| centre < top + h + GAP / 2.0)
            .unwrap_or(rows.len().saturating_sub(1));
        rows.get(row).and_then(|r| r.iter().min().copied()).unwrap_or(0)
    }

    #[must_use]
    pub fn visible(&self) -> Vec<usize> {
        if self.memory.layout == Layout::Single {
            return vec![self.page()];
        }
        let (from, to) = (self.scroll - self.viewport.height * 0.5, self.scroll + self.viewport.height * 1.5);
        let rows = self.rows();
        let heights = self.row_heights(&rows);
        let tops = Self::row_tops(&heights);
        rows.into_iter()
            .zip(tops.iter().zip(&heights))
            .filter(|(_, (top, h))| **top + **h >= from && **top <= to)
            .flat_map(|(row, _)| row)
            .collect()
    }

    #[must_use]
    pub fn tile(&self, page: usize) -> Option<Handle> {
        let paper = self.memory.paper;
        let wanted = Self::step_for(self.zoom(), self.dpr);
        if let Some(handle) = self.tiles.get(&(page, wanted, paper)) {
            return Some(handle.clone());
        }
        self.tiles
            .iter()
            .filter(|((p, _, pp), _)| *p == page && *pp == paper)
            .min_by_key(|((_, step, _), _)| step.abs_diff(wanted))
            .map(|(_, handle)| handle.clone())
            .or_else(|| self.tiles.iter().find(|((p, _, _), _)| *p == page).map(|(_, h)| h.clone()))
    }

    #[must_use]
    pub fn within(&self, y: f32) -> f32 {
        let heights = self.row_heights(&self.rows());
        let tall = heights.iter().map(|h| h + GAP).sum::<f32>() - GAP + 2.0 * MARGIN;
        y.clamp(0.0, (tall - self.viewport.height).max(0.0))
    }

    pub fn resize(&mut self, viewport: iced::Size) {
        let page = self.page();
        let tall = self.size(page).h.max(1.0);
        let place = (self.scroll - self.top_of(page)) / (tall * self.zoom());
        self.viewport = viewport;
        self.scroll = self.within(self.top_of(page) + place * tall * self.zoom());
    }

    #[must_use]
    pub fn thumb_height(&self, page: usize) -> f32 {
        let size = self.size(page);
        (THUMB_WIDTH * (size.h / size.w.max(1.0))).round() + THUMB_FRAME
    }

    #[must_use]
    pub fn thumb_rows(&self) -> Range<usize> {
        let (from, to) = (self.thumbs_scroll - self.viewport.height, self.thumbs_scroll + self.viewport.height * 2.0);
        let mut bottom = 0.0;
        let mut seen = (0..self.count()).filter(|page| {
            let top = bottom;
            bottom = top + self.thumb_height(*page) + THUMB_GAP;
            bottom >= from && top <= to
        });
        let Some(first) = seen.next() else {
            return 0..0;
        };
        first..seen.last().unwrap_or(first) + 1
    }

    #[must_use]
    pub fn thumbs_on_screen(&self) -> Vec<usize> {
        let linked = match self.hover {
            Some(Hover::Link(page, index)) => self.links.get(&page).and_then(|links| links.get(index)),
            _ => None,
        };
        let linked = linked.and_then(|link| if let Target::Page(to) = link.target { Some(to) } else { None });
        let shown = if self.present.is_some() {
            self.page() + 1..self.page() + 2
        } else if let Some(org) = &self.organizer {
            let seen = (self.viewport.width * self.viewport.height / ORGANIZER_CELL) as usize + 72;
            org.first.saturating_sub(seen)..org.first + seen
        } else if !self.bare && self.memory.side && self.memory.tab == Tab::Thumbs {
            self.thumb_rows()
        } else {
            0..0
        };
        shown.chain(linked).filter(|page| *page < self.count()).collect()
    }

    pub fn store_tile(&mut self, key: (usize, usize, Paper), handle: Handle) {
        self.pending.remove(&key);
        self.opened.broken.retain(|page| *page != key.0);
        self.failed.retain(|(page, _)| *page != key.0);
        self.tiles.insert(key, handle);
        self.order.retain(|k| *k != key);
        self.order.push_back(key);
        let shown = self.shown_tiles();
        let mut total: usize = self.tiles.values().map(bytes).sum();
        let mut at = 0;
        while (self.order.len() > TILE_LIMIT || total > TILE_BYTES)
            && let Some(old) = self.order.get(at).copied()
        {
            let stands_in = shown.iter().any(|key| key.0 == old.0 && !self.tiles.contains_key(key));
            if shown.contains(&old) || stands_in {
                at += 1;
                continue;
            }
            self.order.remove(at);
            total -= self.tiles.remove(&old).as_ref().map_or(0, bytes);
        }
    }

    #[must_use]
    pub fn shown_tiles(&self) -> Vec<(usize, usize, Paper)> {
        let step = Self::step_for(self.zoom(), self.dpr);
        let paper = self.memory.paper;
        self.visible().into_iter().map(|p| (p, step, paper)).collect()
    }

    #[must_use]
    pub fn lacks(&self, key: &(usize, usize, Paper)) -> bool {
        !self.tiles.contains_key(key) && !self.pending.contains(key) && !self.failed.contains(&(key.0, key.1))
    }
}
