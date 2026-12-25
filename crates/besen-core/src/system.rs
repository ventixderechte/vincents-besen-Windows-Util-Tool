//! Read-only information about the computer.

use crate::{
    Result,
    win::{self, drives::Drive, sysinfo::Memory},
};

#[derive(Debug, Clone)]
pub struct SystemInfo {
    /// Each part is optional: one failing query must not hide the others.
    pub windows_name: Option<String>,
    pub windows_version: Option<String>,
    pub windows_build: Option<String>,
    pub cpu: Option<String>,
    pub logical_processors: Option<usize>,
    pub memory: Option<Memory>,
    pub gpus: Vec<String>,
    pub drives: Vec<Drive>,
}

impl SystemInfo {
    /// Queries everything. May take a while on slow drives, so call it from a worker thread.
    pub fn collect() -> Self {
        let build = log_failure("windows build", win::sysinfo::build_number());
        let registry = log_failure("windows version", win::sysinfo::version_strings());
        let (product, version, revision) = match registry {
            Some(v) => (Some(v.product_name), v.display_version, v.revision),
            None => (None, None, None),
        };
        Self {
            windows_name: product.map(|name| product_name(&name, build)),
            windows_version: version,
            windows_build: build.map(|build| match revision {
                Some(revision) => format!("{build}.{revision}"),
                None => build.to_string(),
            }),
            cpu: log_failure("cpu", win::sysinfo::cpu_name()),
            logical_processors: std::thread::available_parallelism().ok().map(Into::into),
            memory: log_failure("memory", win::sysinfo::memory()),
            gpus: log_failure("gpu", win::sysinfo::gpu_names()).unwrap_or_default(),
            drives: log_failure("drives", win::drives::list()).unwrap_or_default(),
        }
    }
}

fn log_failure<T>(what: &str, result: Result<T>) -> Option<T> {
    result
        .inspect_err(|error| tracing::warn!(what, %error, "system query failed"))
        .ok()
}

/// The registry still says "Windows 10" on Windows 11. Builds from 22000 on are Windows 11.
fn product_name(registry_name: &str, build: Option<u32>) -> String {
    match build {
        Some(22000..) => registry_name.replacen("Windows 10", "Windows 11", 1),
        _ => registry_name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_11_is_recognized_by_its_build() {
        let name = "Windows 10 Home";
        assert_eq!(product_name(name, Some(26300)), "Windows 11 Home");
        assert_eq!(product_name(name, Some(22000)), "Windows 11 Home");
        assert_eq!(product_name(name, Some(19045)), "Windows 10 Home");
        assert_eq!(product_name(name, None), "Windows 10 Home");
    }

    /// Reads real system data but changes nothing.
    #[test]
    fn collect_returns_plausible_values() {
        let info = SystemInfo::collect();
        assert!(info.windows_name.unwrap().starts_with("Windows"));
        assert!(info.windows_build.is_some());
        assert!(!info.cpu.unwrap().is_empty());
        let memory = info.memory.unwrap();
        assert!(memory.total > 0 && memory.available <= memory.total);
        assert!(!info.drives.is_empty());
        assert!(info.drives.iter().all(|d| d.free <= d.total));
    }
}
