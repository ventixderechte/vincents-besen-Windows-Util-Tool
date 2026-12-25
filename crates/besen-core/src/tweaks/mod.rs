//! Settings of Windows that the user may switch, each of them back again, and apps that come with
//! Windows and may be removed.
//!
//! The list is part of the program. Every entry is something Microsoft documents, or is marked as
//! observed. Left out on purpose is what other tools offer but Microsoft advises against, such as
//! turning off SysMain, error reports, updates or the virus protection.

mod catalog;
mod host;

pub use catalog::CATALOG;
#[cfg(any(test, debug_assertions))]
pub use host::Sandbox;
pub use host::{Host, Start, Windows};

use crate::{Result, lang::t};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Distractions,
    Privacy,
    Gaming,
    Services,
    Apps,
}

#[derive(Debug)]
pub enum Action {
    /// Key, name and number for all users. Turned off again, the values are removed.
    Policy(&'static [(&'static str, &'static str, u32)]),
    /// Turns a service off. The second part is how Windows starts it by default.
    Service(&'static str, Start),
    EvenPointer,
    HighPerformance,
    /// Name of the package. Can only be undone in the Microsoft Store.
    RemoveApp(&'static str),
}

#[derive(Debug)]
pub struct Tweak {
    pub id: &'static str,
    pub section: Section,
    /// German and English.
    pub name: (&'static str, &'static str),
    pub effect: (&'static str, &'static str),
    /// Suits practically everybody.
    pub recommended: bool,
    pub action: Action,
}

impl Tweak {
    pub fn name(&self) -> &'static str {
        t(self.name.0, self.name.1)
    }

    pub fn effect(&self) -> &'static str {
        t(self.effect.0, self.effect.1)
    }

    pub fn needs_admin(&self) -> bool {
        matches!(self.action, Action::Policy(_) | Action::Service(..))
    }

    pub fn is_reversible(&self) -> bool {
        !matches!(self.action, Action::RemoveApp(_))
    }

    /// Whether the tweak is in effect. `None` if this computer has nothing to switch.
    fn state(&self, host: &dyn Host, apps: &[String]) -> Result<Option<bool>> {
        Ok(match self.action {
            Action::Policy(values) => {
                let mut on = true;
                for (key, name, value) in values {
                    on &= host.policy(key, name)? == Some(*value);
                }
                Some(on)
            }
            Action::Service(name, _) => host.service(name)?.map(|start| start == Start::Disabled),
            Action::EvenPointer => Some(!host.pointer_precision()?),
            Action::HighPerformance => host.high_performance()?,
            Action::RemoveApp(name) => apps.iter().any(|app| app == name).then_some(false),
        })
    }

    fn set(&self, host: &dyn Host, on: bool) -> Result<()> {
        match self.action {
            Action::Policy(values) => values.iter().try_for_each(|(key, name, value)| {
                host.set_policy(key, name, on.then_some(*value))
            }),
            Action::Service(name, default) => {
                host.set_service(name, if on { Start::Disabled } else { default })
            }
            Action::EvenPointer => host.set_pointer_precision(!on),
            Action::HighPerformance => host.set_high_performance(on),
            Action::RemoveApp(name) if on => host.remove_app(name),
            Action::RemoveApp(_) => Ok(()),
        }
    }
}

pub fn find(id: &str) -> Option<&'static Tweak> {
    CATALOG.iter().find(|tweak| tweak.id == id)
}

/// Everything that can be switched on this computer, and whether it is. What cannot be read is
/// left out and logged.
pub fn list(host: &dyn Host) -> Vec<(&'static Tweak, bool)> {
    let apps = host.apps().unwrap_or_else(|error| {
        tracing::warn!(%error, "apps could not be listed");
        vec![]
    });
    let state = |tweak: &'static Tweak| match tweak.state(host, &apps) {
        Ok(state) => state.map(|on| (tweak, on)),
        Err(error) => {
            tracing::warn!(%error, id = tweak.id, "setting could not be read");
            None
        }
    };
    CATALOG.iter().filter_map(state).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub id: String,
    pub on: bool,
}

/// Changes the user has seen and agreed to.
#[derive(Debug)]
pub struct ConfirmedChanges(Vec<Change>);

impl ConfirmedChanges {
    /// Call it only after the user has confirmed exactly these changes.
    pub fn new(changes: Vec<Change>) -> Self {
        Self(changes)
    }

    /// Those that need administrator rights, or the others.
    pub fn part(&self, admin: bool) -> Vec<Change> {
        let belongs = |change: &&Change| find(&change.id).is_some_and(|t| t.needs_admin() == admin);
        self.0.iter().filter(belongs).cloned().collect()
    }
}

/// The tweaks behind the changes. `None` if one is unknown, repeated or needs other rights.
pub(crate) fn resolve(changes: &[Change], admin: bool) -> Option<Vec<(&'static Tweak, bool)>> {
    let mut chosen: Vec<(&Tweak, bool)> = vec![];
    for change in changes {
        let tweak = find(&change.id).filter(|tweak| tweak.needs_admin() == admin)?;
        if chosen.iter().any(|(other, _)| other.id == tweak.id) {
            return None;
        }
        chosen.push((tweak, change.on));
    }
    Some(chosen)
}

/// Carries out the changes and returns the ids of those that did not work. Each one is read again
/// afterwards, because Windows may accept a change and still ignore it.
pub(crate) fn apply(host: &dyn Host, changes: &[(&'static Tweak, bool)]) -> Vec<String> {
    let works = |tweak: &Tweak, on: bool| -> Result<bool> {
        tweak.set(host, on)?;
        let state = tweak.state(host, &host.apps().unwrap_or_default())?;
        Ok(match tweak.action {
            Action::RemoveApp(_) => state.is_none(),
            _ => state == Some(on),
        })
    };
    let mut failed = vec![];
    for (tweak, on) in changes {
        let result = works(tweak, *on);
        tracing::info!(id = tweak.id, on, ?result, "setting changed");
        if !matches!(result, Ok(true)) {
            failed.push(tweak.id.to_owned());
        }
    }
    failed
}

/// Carries out the part that needs no administrator rights. Returns the ids that did not work.
pub fn apply_own(host: &dyn Host, changes: &ConfirmedChanges) -> Vec<String> {
    apply(
        host,
        &resolve(&changes.part(false), false).unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests;
