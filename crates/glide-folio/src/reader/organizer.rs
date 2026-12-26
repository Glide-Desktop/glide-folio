use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use iced::widget::image::Handle;

use crate::doc::write::{PageOp, PageSource};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgPage {
    pub source: PageSource,
    pub rotate: i64,
    pub removed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Organizer {
    pub pages: Vec<OrgPage>,
    pub selected: BTreeSet<usize>,
    pub anchor: Option<usize>,
    pub extra: HashMap<(PathBuf, usize), Handle>,
    pub first: usize,
}

impl Organizer {
    #[must_use]
    pub fn new(count: usize) -> Self {
        Self {
            pages: (0..count).map(|i| OrgPage { source: PageSource::Here(i), rotate: 0, removed: false }).collect(),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn kept(&self) -> usize {
        self.pages.iter().filter(|p| !p.removed).count()
    }

    pub fn rotate(&mut self, by: i64) {
        for index in &self.selected {
            if let Some(page) = self.pages.get_mut(*index) {
                page.rotate = (page.rotate + by).rem_euclid(360);
            }
        }
    }

    pub fn remove(&mut self) {
        for index in &self.selected {
            if let Some(page) = self.pages.get_mut(*index) {
                page.removed = true;
            }
        }
        self.selected.clear();
    }

    pub fn pick(&mut self, index: usize, range: bool, toggle: bool) {
        if range && let Some(anchor) = self.anchor {
            let (a, b) = (anchor.min(index), anchor.max(index));
            self.selected = (a..=b).collect();
            return;
        }
        if toggle {
            if !self.selected.remove(&index) {
                self.selected.insert(index);
            }
        } else if self.selected.len() == 1 && self.selected.contains(&index) {
            self.selected.clear();
        } else {
            self.selected = BTreeSet::from([index]);
        }
        self.anchor = Some(index);
    }

    #[must_use]
    pub fn ops(&self, only_selected: bool) -> Vec<PageOp> {
        self.pages
            .iter()
            .enumerate()
            .filter(|(i, p)| !p.removed && (!only_selected || self.selected.contains(i)))
            .map(|(_, p)| PageOp { source: p.source.clone(), rotate: p.rotate })
            .collect()
    }
}
