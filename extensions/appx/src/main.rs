// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use clap::Parser;
use rust_i18n::t;
use std::process::ExitCode;

rust_i18n::i18n!("locales", fallback = "en-us");

const EXIT_DISCOVERY_ERROR: u8 = 1;

#[derive(Parser)]
#[command(about = t!("main.about").to_string())]
struct Args {
    #[arg(long, help = t!("main.extensions").to_string())]
    extensions: String,
}

fn write_error(message: &str) {
    eprintln!("{}", serde_json::json!({"error": message}));
}

/// Parse a comma separated list of file extensions into lowercase suffixes.
fn parse_extensions(extensions: &str) -> Vec<String> {
    extensions
        .split(',')
        .map(|ext| ext.trim().trim_matches('"').trim().to_lowercase())
        .filter(|ext| !ext.is_empty())
        .collect()
}

/// Returns true if the file name ends with one of the extensions, ignoring case.
fn matches_extension(file_name: &str, extensions: &[String]) -> bool {
    let file_name = file_name.to_lowercase();
    extensions.iter().any(|ext| file_name.ends_with(ext.as_str()))
}

#[cfg(not(windows))]
fn main() -> ExitCode {
    write_error(&t!("main.windowsOnly"));
    ExitCode::from(EXIT_DISCOVERY_ERROR)
}

#[cfg(windows)]
fn main() -> ExitCode {
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) => {
            let code = if error.use_stderr() { EXIT_DISCOVERY_ERROR } else { 0 };
            let _ = error.print();
            return ExitCode::from(code);
        }
    };

    let extensions = parse_extensions(&args.extensions);
    match appx::discover(&extensions) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            write_error(&message);
            ExitCode::from(EXIT_DISCOVERY_ERROR)
        }
    }
}

#[cfg(windows)]
mod appx {
    use super::matches_extension;
    use rust_i18n::t;
    use std::{fs, io::Write, os::windows::fs::MetadataExt, path::Path};
    use windows::{
        core::HSTRING,
        Management::Deployment::{PackageManager, PackageTypes},
        Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM},
        Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED},
    };

    /// Enumerate Appx packages installed for the current user and write a JSON line
    /// for each file in a package's install location matching one of the extensions.
    pub fn discover(extensions: &[String]) -> Result<(), String> {
        if extensions.is_empty() {
            return Ok(());
        }

        // SAFETY: initializing COM for this thread before using WinRT APIs.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if let Err(error) = hr.ok() {
            return Err(t!("main.comInitFailed", error = error.to_string()).to_string());
        }

        let package_manager = PackageManager::new()
            .map_err(|error| t!("main.packageManagerFailed", error = error.to_string()).to_string())?;
        // An empty user security identifier refers to the current user.
        let packages = package_manager
            .FindPackagesByUserSecurityIdWithPackageTypes(&HSTRING::new(), PackageTypes::Main | PackageTypes::Framework)
            .map_err(|error| t!("main.findPackagesFailed", error = error.to_string()).to_string())?;

        let mut stdout = std::io::stdout().lock();
        for package in packages {
            // `InstalledPath` requires Windows 10 2004; fall back to `InstalledLocation` on older builds.
            let install_path = package
                .InstalledPath()
                .or_else(|_| package.InstalledLocation().and_then(|location| location.Path()));
            let Ok(install_path) = install_path else {
                continue;
            };
            let install_path = install_path.to_string_lossy();
            if install_path.is_empty() {
                continue;
            }
            for manifest_path in find_manifests(Path::new(&install_path), extensions) {
                let line = serde_json::json!({ "manifestPath": manifest_path });
                if writeln!(stdout, "{line}").is_err() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Return files directly within `dir` that match one of the extensions.
    /// Hidden and system files are skipped, and directories that cannot be read are ignored.
    fn find_manifests(dir: &Path, extensions: &[String]) -> Vec<String> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut manifests: Vec<String> = entries
            .flatten()
            .filter(|entry| {
                entry.metadata().is_ok_and(|metadata| {
                    metadata.is_file() && metadata.file_attributes() & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) == 0
                })
            })
            .filter(|entry| matches_extension(&entry.file_name().to_string_lossy(), extensions))
            .map(|entry| entry.path().to_string_lossy().to_string())
            .collect();
        manifests.sort();
        manifests
    }
}

#[cfg(test)]
mod tests {
    use super::{matches_extension, parse_extensions};

    #[test]
    fn parses_quoted_and_padded_extensions() {
        assert_eq!(
            parse_extensions("\".dsc.resource.json, .DSC.Resource.yaml,,\""),
            vec![".dsc.resource.json".to_string(), ".dsc.resource.yaml".to_string()]
        );
    }

    #[test]
    fn matches_extension_ignoring_case() {
        let extensions = parse_extensions(".dsc.resource.json");
        assert!(matches_extension("Foo.DSC.Resource.JSON", &extensions));
        assert!(!matches_extension("foo.dsc.resource.json.bak", &extensions));
    }
}
