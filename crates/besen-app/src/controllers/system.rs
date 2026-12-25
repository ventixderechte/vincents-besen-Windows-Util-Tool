use crate::{
    jobs,
    ui::{AppState, AppWindow, DriveRow, LoadState, SystemRows},
};
use besen_core::lang::t;
use besen_core::tr;
use besen_core::{
    format,
    system::SystemInfo,
    win::{drives::Drive, sysinfo::Memory},
};
use slint::{ComponentHandle, ModelRc, VecModel};

fn unknown() -> &'static str {
    t("Nicht ermittelbar", "Unknown")
}

/// Below this share of free space a drive is marked as low.
const LOW_SPACE: f32 = 0.10;

pub fn connect(ui: &AppWindow) {
    let weak = ui.as_weak();
    ui.global::<AppState>().on_refresh_system(move || {
        if let Some(ui) = weak.upgrade() {
            refresh(&ui);
        }
    });
    refresh(ui);
}

fn refresh(ui: &AppWindow) {
    ui.global::<AppState>().set_system_state(LoadState::Loading);
    let started = jobs::spawn(
        "system-info",
        ui.as_weak(),
        SystemInfo::collect,
        |ui, info| show(&ui, info.ok().as_ref()),
    );
    if let Err(error) = started {
        tracing::error!(%error, "thread could not be started");
        show(ui, None);
    }
}

fn show(ui: &AppWindow, info: Option<&SystemInfo>) {
    let state = ui.global::<AppState>();
    let drives: Vec<_> = info
        .map_or(&[][..], |i| &i.drives)
        .iter()
        .map(drive_row)
        .collect();
    state.set_drives(ModelRc::new(VecModel::from(drives)));
    state.set_system(system_rows(info));
    state.set_system_state(LoadState::Ready);
}

fn drive_row(drive: &Drive) -> DriveRow {
    let letter = drive.root.trim_end_matches('\\');
    let name = if drive.label.is_empty() {
        letter.to_owned()
    } else {
        format!("{} ({letter})", drive.label)
    };
    DriveRow {
        root: drive.root.as_str().into(),
        name: name.into(),
        free: format::bytes(drive.free).into(),
        summary: tr!(
            "{} von {} belegt, {}",
            "{} of {} used, {}",
            format::bytes(drive.used()),
            format::bytes(drive.total),
            drive.file_system
        )
        .into(),
        used: format::ratio(drive.used(), drive.total),
        low: drive.total > 0 && format::ratio(drive.free, drive.total) < LOW_SPACE,
    }
}

fn system_rows(info: Option<&SystemInfo>) -> SystemRows {
    let text = |value: Option<String>| value.unwrap_or_else(|| unknown().to_owned()).into();
    let Some(info) = info else {
        return SystemRows {
            windows: unknown().into(),
            version: unknown().into(),
            cpu: unknown().into(),
            gpu: unknown().into(),
            memory: unknown().into(),
            memory_usage: unknown().into(),
            memory_used: 0.0,
        };
    };
    let version = match (&info.windows_version, &info.windows_build) {
        (Some(version), Some(build)) => Some(format!("{version} (Build {build})")),
        (None, Some(build)) => Some(format!("Build {build}")),
        (version, None) => version.clone(),
    };
    let cpu = info.cpu.as_ref().map(|cpu| match info.logical_processors {
        Some(count) => format!("{cpu}, {count} Threads"),
        None => cpu.clone(),
    });
    let used = info.memory.map(|m: Memory| m.total - m.available);
    SystemRows {
        windows: text(info.windows_name.clone()),
        version: text(version),
        cpu: text(cpu),
        gpu: text((!info.gpus.is_empty()).then(|| info.gpus.join(", "))),
        memory: text(info.memory.map(|m| format::bytes(m.total))),
        memory_usage: text(used.map(format::bytes)),
        memory_used: info
            .memory
            .zip(used)
            .map_or(0.0, |(m, used)| format::ratio(used, m.total)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1024 * 1024 * 1024;

    fn drive(label: &str, free: u64) -> Drive {
        Drive {
            root: "C:\\".into(),
            label: label.into(),
            file_system: "NTFS".into(),
            total: 100 * GB,
            free,
        }
    }

    #[test]
    fn drive_row_names_and_sums_up_the_drive() {
        let row = drive_row(&drive("System", 25 * GB));
        assert_eq!(row.name, "System (C:)");
        assert_eq!(row.free, "25,0 GB");
        assert_eq!(row.summary, "75,0 GB von 100,0 GB belegt, NTFS");
        assert_eq!(row.used, 0.75);
        assert!(!row.low);
        assert_eq!(drive_row(&drive("", GB)).name, "C:");
    }

    #[test]
    fn low_space_starts_below_ten_percent() {
        assert!(!drive_row(&drive("", 10 * GB)).low);
        assert!(drive_row(&drive("", 9 * GB)).low);
    }

    #[test]
    fn missing_values_are_named_as_such() {
        let rows = system_rows(None);
        assert_eq!(rows.cpu, unknown());
        assert_eq!(rows.memory_used, 0.0);
    }
}
