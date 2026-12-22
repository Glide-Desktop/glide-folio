use iced::widget::image::Handle;

use super::{Doc, GAP, MARGIN, STEPS, TILE_LIMIT};
use crate::doc::Size;
use crate::store::{Layout, Paper, Zoom};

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

    pub fn store_tile(&mut self, key: (usize, usize, Paper), handle: Handle) {
        self.pending.remove(&key);
        self.opened.broken.retain(|page| *page != key.0);
        self.failed.retain(|(page, _)| *page != key.0);
        self.tiles.insert(key, handle);
        self.order.retain(|k| *k != key);
        self.order.push_back(key);
        while self.order.len() > TILE_LIMIT {
            if let Some(old) = self.order.pop_front() {
                self.tiles.remove(&old);
            }
        }
    }

    #[must_use]
    pub fn missing_tiles(&self) -> Vec<(usize, usize, Paper)> {
        let step = Self::step_for(self.zoom(), self.dpr);
        let paper = self.memory.paper;
        self.visible()
            .into_iter()
            .map(|p| (p, step, paper))
            .filter(|key| {
                !self.tiles.contains_key(key) && !self.pending.contains(key) && !self.failed.contains(&(key.0, key.1))
            })
            .collect()
    }
}
