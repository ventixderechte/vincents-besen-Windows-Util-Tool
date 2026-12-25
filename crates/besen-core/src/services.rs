//! Finds services that keep the computer busy. Only reads: turning one off is up to `tweaks`.

use crate::{
    Result,
    startup::{command, system_folders},
    tweaks::{self, Action, Tweak},
    win::{
        self,
        counters::{Processes, Usage},
        service,
        signature::Signature,
    },
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

/// Long enough to even out short peaks.
const MEASURED: Duration = Duration::from_secs(5);

/// From here on a service counts as noticeable. Our own choice, not a rule of Windows.
const BUSY_CPU: f32 = 1.0;
const BUSY_MEMORY: u64 = 150 << 20;
const BUSY_TRANSFER: u64 = 1 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Maker {
    Windows,
    /// The driver of a device. Microsoft has signed it, but not written it.
    Device,
    /// Name in the certificate.
    Program(String),
    /// Without a signature that Windows trusts.
    Unsigned,
    /// Windows does not reveal the file, or it is not readable.
    Unknown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Load {
    /// Share of the whole computer in percent.
    pub cpu: f32,
    /// Bytes per second from and to drives, network and devices.
    pub transfer: u64,
    pub memory: u64,
}

impl Load {
    pub fn is_busy(&self) -> bool {
        self.stands_out().contains(&true)
    }

    /// Whether processor, memory and transfer are noticeable.
    pub fn stands_out(&self) -> [bool; 3] {
        [
            self.cpu >= BUSY_CPU,
            self.memory >= BUSY_MEMORY,
            self.transfer >= BUSY_TRANSFER,
        ]
    }

    fn between(before: &Usage, after: &Usage, cores: usize) -> Option<Self> {
        let elapsed = after.at - before.at;
        let cpu = after.cpu - before.cpu;
        let transferred = after.transferred - before.transferred;
        // Negative values mean that another process has got the same id.
        if elapsed <= 0 || cpu < 0 || transferred < 0 {
            return None;
        }
        let elapsed = elapsed as f64;
        Some(Self {
            cpu: (cpu as f64 / elapsed / cores.max(1) as f64 * 100.0).min(100.0) as f32,
            transfer: (transferred as f64 / (elapsed / 1e7)) as u64,
            memory: u64::try_from(after.memory).unwrap_or(0),
        })
    }
}

#[derive(Debug)]
pub struct Service {
    pub name: String,
    pub display: String,
    /// Written by its maker, in the language of Windows. May be empty.
    pub description: String,
    pub maker: Maker,
    /// `None` if it could not be measured, for example because the service has just started.
    pub load: Option<Load>,
    /// Other services in the same process. Windows only measures all of them together.
    pub shares_with: Vec<String>,
    /// How to turn it off, if Microsoft considers it dispensable.
    pub tweak: Option<&'static Tweak>,
}

/// Measures all running services for a few seconds, the busiest first. Call it from a worker
/// thread.
///
/// # Errors
/// Fails if Windows does not list the services or does not deliver the measurements.
pub fn scan() -> Result<Vec<Service>> {
    let processes = Processes::open()?;
    let before = processes.read()?;
    thread::sleep(MEASURED);
    let after = processes.read()?;
    // Only now, because checking signatures makes other services work.
    let running = service::running()?;
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let folders = system_folders();
    let mut checked = HashMap::new();
    let mut found: Vec<_> = running
        .iter()
        .map(|entry| {
            let (command, description) = match service::about(&entry.name) {
                Ok(about) => about.unwrap_or_default(),
                Err(error) => {
                    tracing::debug!(%error, "service without details");
                    Default::default()
                }
            };
            let load = before
                .get(&entry.process)
                .zip(after.get(&entry.process))
                .and_then(|(before, after)| Load::between(before, after, cores));
            let others = running
                .iter()
                .filter(|other| other.process == entry.process && other.name != entry.name);
            Service {
                maker: maker(&entry.name, &command, &folders, &mut checked),
                name: entry.name.clone(),
                display: entry.display.clone(),
                description,
                load,
                shares_with: others.map(|other| other.display.clone()).collect(),
                tweak: tweak(&entry.name),
            }
        })
        .collect();
    sort(&mut found);
    Ok(found)
}

fn tweak(name: &str) -> Option<&'static Tweak> {
    tweaks::CATALOG.iter().find(
        |tweak| matches!(tweak.action, Action::Service(known, _) if known.eq_ignore_ascii_case(name)),
    )
}

fn sort(services: &mut [Service]) {
    let key = |service: &Service| service.load.unwrap_or_default();
    services.sort_by(|a, b| {
        let (x, y) = (key(a), key(b));
        // Tiny differences in processor time say nothing, then the memory decides.
        let tenths = |load: &Load| (load.cpu * 10.0) as u32;
        (y.is_busy(), tenths(&y), y.memory)
            .cmp(&(x.is_busy(), tenths(&x), x.memory))
            .then_with(|| a.display.cmp(&b.display))
    });
}

fn maker(
    name: &str,
    command: &str,
    folders: &[PathBuf],
    checked: &mut HashMap<PathBuf, Signature>,
) -> Maker {
    let exists = |path: &Path| win::drives::is_local(path) && path.is_file();
    let command = win::autostart::expand(command);
    let Some(program) = command::program(&command, folders, &exists) else {
        return Maker::Unknown;
    };
    let hosted = program
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("svchost"));
    let subject = if hosted {
        // Services per user are copies named after a template, such as `CDPUserSvc_4f2a1`.
        let template = name.rsplit_once('_').map(|(template, _)| template);
        let library = service::library(name).or_else(|| template.and_then(service::library));
        match library {
            Some(library) => PathBuf::from(win::autostart::expand(&library)),
            // The host alone says nothing about what it runs.
            None => return Maker::Unknown,
        }
    } else {
        program
    };
    let signature = checked
        .entry(subject)
        .or_insert_with_key(|path| win::signature::check(path));
    from_signature(signature)
}

fn from_signature(signature: &Signature) -> Maker {
    match signature {
        Signature::Valid(name) if name == "Microsoft Windows Hardware Compatibility Publisher" => {
            Maker::Device
        }
        Signature::Valid(name) if name.starts_with("Microsoft Windows") => Maker::Windows,
        Signature::Valid(name) => Maker::Program(name.clone()),
        Signature::Unsigned | Signature::Untrusted => Maker::Unsigned,
        Signature::Missing | Signature::NotChecked => Maker::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(cpu: i64, at: i64, transferred: i64) -> Usage {
        Usage {
            cpu,
            at,
            transferred,
            memory: 5 << 20,
        }
    }

    #[test]
    fn load_is_the_share_of_the_whole_computer() {
        // Two of eight cores for five seconds, and 10 MB in this time.
        let before = usage(1_000, 7_000, 500);
        let after = usage(1_000 + 100_000_000, 7_000 + 50_000_000, 500 + (10 << 20));
        let load = Load::between(&before, &after, 8).unwrap();
        assert!((load.cpu - 25.0).abs() < 0.01);
        assert_eq!((load.transfer, load.memory), (2 << 20, 5 << 20));
        assert!(load.is_busy());
    }

    #[test]
    fn a_reused_process_id_is_not_measured() {
        let old = usage(9_000, 1_000, 9_000);
        assert_eq!(Load::between(&old, &usage(10, 2_000, 9_500), 4), None);
        assert_eq!(Load::between(&old, &usage(9_500, 2_000, 10), 4), None);
        assert_eq!(Load::between(&old, &old, 4), None);
    }

    #[test]
    fn the_signature_tells_the_maker() {
        let signed = |name: &str| from_signature(&Signature::Valid(name.into()));
        assert_eq!(signed("Microsoft Windows"), Maker::Windows);
        assert_eq!(signed("Microsoft Windows Publisher"), Maker::Windows);
        assert_eq!(
            signed("Microsoft Windows Hardware Compatibility Publisher"),
            Maker::Device
        );
        assert_eq!(
            signed("Microsoft Corporation"),
            Maker::Program("Microsoft Corporation".into())
        );
        for (signature, maker) in [
            (Signature::Unsigned, Maker::Unsigned),
            (Signature::Untrusted, Maker::Unsigned),
            (Signature::Missing, Maker::Unknown),
            (Signature::NotChecked, Maker::Unknown),
        ] {
            assert_eq!(from_signature(&signature), maker);
        }
    }

    #[test]
    fn busy_services_come_first() {
        let service = |name: &str, load| Service {
            name: name.into(),
            display: name.into(),
            description: String::new(),
            maker: Maker::Windows,
            load,
            shares_with: vec![],
            tweak: None,
        };
        let load = |cpu, memory| {
            Some(Load {
                cpu,
                memory,
                transfer: 0,
            })
        };
        let mut all = [
            service("unknown", None),
            service("small", load(0.0, 10 << 20)),
            service("large", load(0.0, 900 << 20)),
            service("working", load(40.0, 10 << 20)),
        ];
        sort(&mut all);
        assert_eq!(
            all.map(|service| service.name),
            ["working", "large", "small", "unknown"]
        );
    }

    #[test]
    fn only_dispensable_services_can_be_turned_off() {
        assert_eq!(tweak("diagtrack").unwrap().id, "service-telemetry");
        for name in ["SysMain", "WSearch", "WinDefend", ""] {
            assert!(tweak(name).is_none());
        }
    }

    /// Reads the services of this computer without changing anything.
    #[test]
    #[ignore = "shows the services of this computer"]
    fn services_of_this_computer() {
        let start = std::time::Instant::now();
        let found = scan().unwrap();
        println!("{} services in {:?}", found.len(), start.elapsed());
        for s in &found {
            println!(
                "{:?} | {} ({}) | {:?} | shares {} | {:?} | {}",
                s.load.map(|l| (l.cpu, l.transfer, l.memory >> 20)),
                s.display,
                s.name,
                s.maker,
                s.shares_with.len(),
                s.tweak.map(|t| t.id),
                s.description.chars().take(60).collect::<String>()
            );
        }
    }
}
