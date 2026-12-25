use super::{Group, Item};
use std::{collections::BTreeSet, sync::Arc};

/// What the user has selected from the result of a search. Cannot be changed any more.
#[derive(Debug)]
pub struct CleanPlan {
    groups: Arc<[Group]>,
    /// Selected items of each group.
    selection: Vec<BTreeSet<usize>>,
}

/// The selected part of one group.
#[derive(Debug)]
pub struct Area<'a> {
    pub group: &'a Group,
    pub items: Vec<&'a Item>,
}

impl Area<'_> {
    pub fn files(&self) -> u64 {
        self.items.iter().map(|item| item.files).sum()
    }

    pub fn bytes(&self) -> u64 {
        self.items.iter().map(|item| item.bytes).sum()
    }
}

impl CleanPlan {
    /// `selection` holds the indexes of the selected items for each group. Groups that must not be
    /// cleaned and unknown indexes are ignored.
    pub fn new(groups: Arc<[Group]>, selection: Vec<BTreeSet<usize>>) -> Self {
        Self { groups, selection }
    }

    /// All groups with at least one selected item.
    pub fn areas(&self) -> Vec<Area<'_>> {
        self.groups
            .iter()
            .zip(&self.selection)
            .filter(|(group, _)| group.is_cleanable())
            .map(|(group, selected)| Area {
                group,
                items: selected
                    .iter()
                    .filter_map(|&i| group.items.get(i))
                    .collect(),
            })
            .filter(|area| !area.items.is_empty())
            .collect()
    }

    /// Indexes of the selected items of one group.
    pub(crate) fn selected(&self, id: &str) -> Vec<usize> {
        self.groups
            .iter()
            .zip(&self.selection)
            .filter(|(group, _)| group.id == id)
            .flat_map(|(_, selected)| selected.iter().copied())
            .collect()
    }

    /// Call this only after the user has seen the plan and agreed to it.
    pub fn confirm(self) -> ConfirmedPlan {
        ConfirmedPlan(self)
    }
}

/// A plan the user agreed to. The only thing that can be executed, and only once.
#[derive(Debug)]
pub struct ConfirmedPlan(pub(super) CleanPlan);

impl ConfirmedPlan {
    pub(crate) fn plan(&self) -> &CleanPlan {
        &self.0
    }

    /// Display name of a group, or the id if the plan does not know it.
    pub(crate) fn name(&self, id: &str) -> String {
        let group = self.0.groups.iter().find(|group| group.id == id);
        group.map_or(id, |group| &group.name).to_owned()
    }

    /// Whether a part of the plan is up to the elevated worker.
    pub fn needs_elevation(&self) -> bool {
        self.0.areas().iter().any(|area| area.group.is_elevated())
    }
}
