//! Searches this computer and runs all checks of a cleanup without deleting anything.
//! Prints numbers only: `cargo run --release -p besen-core --example dry_run`

use besen_core::{
    browser,
    clean::{self, CleanPlan, Host, WindowsHost},
    fsops::{protect::Protection, walk::ScanControl},
    paths::KnownFolders,
    rules::RuleSet,
};
use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let folders = KnownFolders::from_system()?;
    let rules = RuleSet::built_in()?;
    let protection = Protection::new(&folders);
    let control = ScanControl::default();
    let browsers = browser::detect(&rules.browsers, &folders, &WindowsHost.running()?);
    let mut groups = clean::scan_rules(&rules.rules, &folders, &protection, &control);
    groups.extend(clean::scan_browsers(&browsers, &protection, &control));
    let selection = groups.iter().map(|g| (0..g.items.len()).collect());
    let selection = selection.collect();
    let plan = CleanPlan::new(groups.into(), selection);
    let planned = plan
        .areas()
        .iter()
        .map(|a| a.items.len())
        .collect::<Vec<_>>();
    let report = clean::rehearse(&plan, &folders, &WindowsHost, &control);
    for (area, planned) in report.areas.iter().zip(planned) {
        println!(
            "{}: {planned} items, {} files and {} bytes deletable, skipped {:?}",
            area.id, area.files, area.bytes, area.skipped
        );
    }
    Ok(())
}
