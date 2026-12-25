//! What a tweak may touch. Tests and development builds use an artificial Windows instead.

pub use crate::win::service::Start;
use crate::{
    Result,
    win::{packages, policy, service, tuning},
};
use windows::core::GUID;

const BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
const HIGH_PERFORMANCE: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);

/// The default of Windows for "Enhance pointer precision" [observed on build 26300].
const PRECISION: [i32; 3] = [6, 10, 1];

pub trait Host {
    /// # Errors
    /// Fails if the value cannot be read.
    fn policy(&self, key: &str, name: &str) -> Result<Option<u32>>;
    /// # Errors
    /// Fails if Windows refuses the change.
    fn set_policy(&self, key: &str, name: &str, value: Option<u32>) -> Result<()>;
    /// `None` if there is no such service.
    ///
    /// # Errors
    /// Fails if Windows does not tell.
    fn service(&self, name: &str) -> Result<Option<Start>>;
    /// # Errors
    /// Fails if Windows refuses the change.
    fn set_service(&self, name: &str, start: Start) -> Result<()>;
    /// Whether fast movements move the pointer further than slow ones.
    ///
    /// # Errors
    /// Fails if Windows does not tell.
    fn pointer_precision(&self) -> Result<bool>;
    /// # Errors
    /// Fails if Windows refuses the change.
    fn set_pointer_precision(&self, on: bool) -> Result<()>;
    /// `None` if there is no such plan, or if the user has chosen one that Windows does not come
    /// with. That one is left alone.
    ///
    /// # Errors
    /// Fails if Windows does not tell.
    fn high_performance(&self) -> Result<Option<bool>>;
    /// # Errors
    /// Fails if Windows refuses the change.
    fn set_high_performance(&self, on: bool) -> Result<()>;
    /// # Errors
    /// Fails if Windows does not list them.
    fn apps(&self) -> Result<Vec<String>>;
    /// # Errors
    /// Fails if Windows refuses.
    fn remove_app(&self, name: &str) -> Result<()>;
}

pub struct Windows;

impl Host for Windows {
    fn policy(&self, key: &str, name: &str) -> Result<Option<u32>> {
        policy::read(key, name)
    }

    fn set_policy(&self, key: &str, name: &str, value: Option<u32>) -> Result<()> {
        policy::write(key, name, value)
    }

    fn service(&self, name: &str) -> Result<Option<Start>> {
        service::start(name)
    }

    fn set_service(&self, name: &str, start: Start) -> Result<()> {
        service::set_start(name, start)
    }

    fn pointer_precision(&self) -> Result<bool> {
        Ok(tuning::mouse()?[2] != 0)
    }

    fn set_pointer_precision(&self, on: bool) -> Result<()> {
        tuning::set_mouse(if on { PRECISION } else { [0; 3] })
    }

    fn high_performance(&self) -> Result<Option<bool>> {
        Ok(match tuning::power_plan()? {
            HIGH_PERFORMANCE => Some(true),
            BALANCED => tuning::has_power_plan(&HIGH_PERFORMANCE).then_some(false),
            _ => None,
        })
    }

    fn set_high_performance(&self, on: bool) -> Result<()> {
        tuning::set_power_plan(if on { &HIGH_PERFORMANCE } else { &BALANCED })
    }

    fn apps(&self) -> Result<Vec<String>> {
        packages::names()
    }

    fn remove_app(&self, name: &str) -> Result<()> {
        packages::remove(name)
    }
}

/// Keeps everything in one file, so that the application and its worker see the same.
#[cfg(any(test, debug_assertions))]
pub struct Sandbox(pub std::path::PathBuf);

#[cfg(any(test, debug_assertions))]
#[derive(serde::Serialize, serde::Deserialize)]
struct Artificial {
    policies: std::collections::BTreeMap<String, u32>,
    services: std::collections::BTreeMap<String, Start>,
    precision: bool,
    performance: bool,
    apps: Vec<String>,
}

#[cfg(any(test, debug_assertions))]
impl Sandbox {
    fn load(&self) -> Result<Artificial> {
        match std::fs::read(&self.0) {
            Ok(data) => serde_json::from_slice(&data)
                .map_err(|e| crate::Error::io(&self.0, std::io::Error::other(e))),
            Err(_) => Ok(Artificial {
                policies: Default::default(),
                services: [("DiagTrack", Start::Automatic), ("Fax", Start::Manual)]
                    .map(|(name, start)| (name.to_owned(), start))
                    .into(),
                precision: true,
                performance: false,
                apps: ["Microsoft.BingNews", "Clipchamp.Clipchamp", "Other.App"]
                    .map(str::to_owned)
                    .into(),
            }),
        }
    }

    fn change(&self, change: impl FnOnce(&mut Artificial)) -> Result<()> {
        let mut state = self.load()?;
        change(&mut state);
        let data = serde_json::to_vec(&state)
            .map_err(|e| crate::Error::io(&self.0, std::io::Error::other(e)))?;
        crate::store::replace(&self.0, &data)
    }
}

#[cfg(any(test, debug_assertions))]
impl Host for Sandbox {
    fn policy(&self, key: &str, name: &str) -> Result<Option<u32>> {
        let policies = self.load()?.policies;
        Ok(policies.get(&format!(r"{key}\{name}")).copied())
    }

    fn set_policy(&self, key: &str, name: &str, value: Option<u32>) -> Result<()> {
        let id = format!(r"{key}\{name}");
        self.change(|state| {
            match value {
                Some(value) => state.policies.insert(id, value),
                None => state.policies.remove(&id),
            };
        })
    }

    fn service(&self, name: &str) -> Result<Option<Start>> {
        Ok(self.load()?.services.get(name).copied())
    }

    fn set_service(&self, name: &str, start: Start) -> Result<()> {
        self.change(|state| {
            state.services.insert(name.to_owned(), start);
        })
    }

    fn pointer_precision(&self) -> Result<bool> {
        Ok(self.load()?.precision)
    }

    fn set_pointer_precision(&self, on: bool) -> Result<()> {
        self.change(|state| state.precision = on)
    }

    fn high_performance(&self) -> Result<Option<bool>> {
        Ok(Some(self.load()?.performance))
    }

    fn set_high_performance(&self, on: bool) -> Result<()> {
        self.change(|state| state.performance = on)
    }

    fn apps(&self) -> Result<Vec<String>> {
        Ok(self.load()?.apps)
    }

    fn remove_app(&self, name: &str) -> Result<()> {
        self.change(|state| state.apps.retain(|app| app != name))
    }
}
