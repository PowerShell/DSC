// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::DscError;
use crate::configure::context::Context;
use crate::functions::{FunctionArgKind, Function, FunctionCategory, FunctionMetadata};
use rust_i18n::t;
use serde_json::Value;
use std::{collections::HashMap, env, ffi::OsString, path::PathBuf, sync::{LazyLock, RwLock}};
use tracing::debug;
use which::{which_in, which_in_global};

#[derive(Eq, Hash, PartialEq)]
struct SearchContext {
    path: Option<OsString>,
    cwd: Option<PathBuf>,
    home: Option<OsString>,
}

static LOOKUP_CACHE: LazyLock<RwLock<HashMap<SearchContext, HashMap<String, Value>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn cached_which(exe: &str, search: SearchContext) -> Value {
    if let Some(result) = LOOKUP_CACHE.read().unwrap().get(&search).and_then(|entries| entries.get(exe)) {
        return result.clone();
    }

    let path = search.path.as_deref();
    let found = match &search.cwd {
        Some(cwd) => which_in(exe, path, cwd).ok(),
        None => which_in_global(exe, path).ok().and_then(|mut results| results.next()),
    };
    let result = found.map_or(Value::Null, |path| Value::String(path.to_string_lossy().into_owned()));
    LOOKUP_CACHE.write().unwrap().entry(search).or_default().entry(exe.to_owned()).or_insert(result).clone()
}

#[derive(Debug, Default)]
pub struct TryWhich {}

impl Function for TryWhich {
    fn get_metadata(&self) -> FunctionMetadata {
        FunctionMetadata {
            requires_runtime: true,
            name: "tryWhich".to_string(),
            description: t!("functions.tryWhich.description").to_string(),
            syntax: t!("functions.tryWhich.syntax").to_string(),
            constraints: None,
            category: vec![FunctionCategory::System],
            min_args: 1,
            max_args: 1,
            accepted_arg_ordered_types: vec![vec![FunctionArgKind::String]],
            remaining_arg_accepted_types: None,
            return_types: vec![
                FunctionArgKind::String,
                FunctionArgKind::Null,
            ],
        }
    }

    fn invoke(&self, args: &[Value], _context: &Context) -> Result<Value, DscError> {
        debug!("{}", t!("functions.tryWhich.invoked"));

        let exe = args[0].as_str().unwrap();
        Ok(cached_which(exe, SearchContext {
            path: env::var_os("PATH"),
            cwd: env::current_dir().ok(),
            // `which` expands `~` in PATH entries using the home directory.
            home: env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::{SearchContext, cached_which};
    use crate::configure::context::Context;
    use crate::parser::Statement;
    use serde_json::Value;
    use std::{env, fs, path::Path};

    #[test]
    fn exe_exists() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("[tryWhich('cargo')]", &Context::new()).unwrap();
        #[cfg(windows)]
        assert!(result.as_str().unwrap().to_lowercase().ends_with("\\cargo.exe"));
        #[cfg(not(windows))]
        assert!(result.as_str().unwrap().ends_with("/cargo"));
    }

    #[test]
    fn invalid_exe() {
        let mut parser = Statement::new().unwrap();
        let result = parser.parse_and_execute("[tryWhich('does_not_exist')]", &Context::new()).unwrap();
        assert_eq!(result, Value::Null);
    }

    #[test]
    fn caches_hits_and_misses_per_search_path() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let exe = format!("try-which-test{}", env::consts::EXE_SUFFIX);
        let original = first.path().join(&exe);
        let moved = second.path().join(&exe);
        fs::write(&original, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&original, fs::Permissions::from_mode(0o700)).unwrap();
        }

        let lookup = |path: &Path| cached_which(&exe, SearchContext {
            path: Some(env::join_paths([path]).unwrap()),
            cwd: Some(env::current_dir().unwrap()),
            home: None,
        });
        let expected = Value::String(original.to_string_lossy().into_owned());
        assert_eq!(lookup(first.path()), expected);
        assert_eq!(lookup(second.path()), Value::Null);

        fs::rename(&original, &moved).unwrap();
        assert_eq!(lookup(first.path()), expected);
        assert_eq!(lookup(second.path()), Value::Null);
    }
}
