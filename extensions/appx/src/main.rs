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
        let find_failed = |error: windows::core::Error| t!("main.findPackagesFailed", error = error.to_string()).to_string();
        // An empty user security identifier refers to the current user.
        let packages = package_manager
            .FindPackagesByUserSecurityIdWithPackageTypes(&HSTRING::new(), PackageTypes::Main | PackageTypes::Framework)
            .map_err(find_failed)?;

        // Iterate explicitly because the `IIterable` adapter panics or silently stops on failures.
        let iterator = packages.First().map_err(find_failed)?;
        let mut stdout = std::io::stdout().lock();
        while iterator.HasCurrent().map_err(find_failed)? {
            let package = iterator.Current().map_err(find_failed)?;
            iterator.MoveNext().map_err(find_failed)?;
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
                // Check hidden/system on the entry itself but follow symlinks to decide whether it is a file.
                entry.metadata().is_ok_and(|metadata| {
                    let is_file = if metadata.is_symlink() {
                        fs::metadata(entry.path()).is_ok_and(|target| target.is_file())
                    } else {
                        metadata.is_file()
                    };
                    is_file && metadata.file_attributes() & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) == 0
                })
            })
            .filter(|entry| matches_extension(&entry.file_name().to_string_lossy(), extensions))
            .map(|entry| entry.path().to_string_lossy().to_string())
            .collect();
        manifests.sort();
        manifests
    }

    #[cfg(test)]
    mod tests {
        use super::find_manifests;
        use std::fs;
        use windows::{
            core::HSTRING,
            Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM},
        };

        #[test]
        fn finds_only_visible_top_level_manifests_sorted() {
            let dir = std::env::temp_dir().join(format!("appx-discover-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(dir.join("nested")).unwrap();
            fs::create_dir_all(dir.join("folder.dsc.resource.json")).unwrap();
            for name in ["b.dsc.resource.json", "A.DSC.Resource.JSON", "hidden.dsc.resource.json", "system.dsc.resource.json", "other.txt"] {
                fs::write(dir.join(name), "{}").unwrap();
            }
            fs::write(dir.join("nested").join("nested.dsc.resource.json"), "{}").unwrap();
            unsafe {
                SetFileAttributesW(&HSTRING::from(dir.join("hidden.dsc.resource.json").as_os_str()), FILE_ATTRIBUTE_HIDDEN).unwrap();
                SetFileAttributesW(&HSTRING::from(dir.join("system.dsc.resource.json").as_os_str()), FILE_ATTRIBUTE_SYSTEM).unwrap();
            }

            let manifests = find_manifests(&dir, &[".dsc.resource.json".to_string()]);
            let _ = fs::remove_dir_all(&dir);

            let expected: Vec<String> = ["A.DSC.Resource.JSON", "b.dsc.resource.json"]
                .iter()
                .map(|name| dir.join(name).to_string_lossy().to_string())
                .collect();
            assert_eq!(manifests, expected);
        }

        #[test]
        fn missing_directory_returns_no_manifests() {
            let dir = std::env::temp_dir().join("appx-discover-test-missing-directory");
            assert!(find_manifests(&dir, &[".dsc.resource.json".to_string()]).is_empty());
        }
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
