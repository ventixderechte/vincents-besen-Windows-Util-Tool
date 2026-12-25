//! Apps from the Microsoft Store and those that come with Windows, for the current user.

use crate::Result;
use windows::{
    ApplicationModel::{Package, PackageSignatureKind},
    Management::Deployment::PackageManager,
    core::HSTRING,
};

/// Parts of Windows itself are left out, they cannot be removed.
fn packages(manager: &PackageManager) -> Result<Vec<(String, Package)>> {
    let mut found = vec![];
    // An empty string stands for the current user.
    for package in manager.FindPackagesByUserSecurityId(&HSTRING::new())? {
        if package.SignatureKind()? != PackageSignatureKind::System && !package.IsFramework()? {
            found.push((package.Id()?.Name()?.to_string_lossy(), package));
        }
    }
    Ok(found)
}

/// # Errors
/// Fails if Windows does not list the apps.
pub fn names() -> Result<Vec<String>> {
    let packages = packages(&PackageManager::new()?)?;
    Ok(packages.into_iter().map(|(name, _)| name).collect())
}

/// Removes the app for the current user, including its data. Windows closes it if it is running.
///
/// # Errors
/// Fails if Windows refuses. An app that is not there is no error.
pub fn remove(name: &str) -> Result<()> {
    let manager = PackageManager::new()?;
    for (found, package) in packages(&manager)? {
        if found == name {
            let id = package.Id()?.FullName()?;
            let result = manager.RemovePackageAsync(&id)?.join()?;
            result.ExtendedErrorCode()?.ok()?;
        }
    }
    Ok(())
}
