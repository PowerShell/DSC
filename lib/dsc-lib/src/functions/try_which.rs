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

const MAX_CACHED_LOOKUPS: usize = 128;
const MAX_CACHED_LOOKUP_BYTES: usize = 16 * 1024;

#[derive(Default)]
struct LookupCache {
    generation: u64,
    entries: HashMap<(SearchContext, String), Option<String>>,
}

impl LookupCache {
    fn remember(&mut self, key: (SearchContext, String), result: Option<String>) -> Option<String> {
        let (search, exe) = &key;
        let bytes = exe.capacity() + search.path.as_ref().map_or(0, OsString::capacity)
            + search.cwd.as_ref().map_or(0, PathBuf::capacity) + search.home.as_ref().map_or(0, OsString::capacity)
            + result.as_ref().map_or(0, String::capacity);
        if self.entries.len() >= MAX_CACHED_LOOKUPS || bytes > MAX_CACHED_LOOKUP_BYTES {
            return result;
        }
        self.entries.entry(key).or_insert(result).clone()
    }
}

static LOOKUP_CACHE: LazyLock<RwLock<LookupCache>> = LazyLock::new(|| RwLock::new(LookupCache::default()));

pub(crate) fn clear_lookup_cache() {
    let mut cache = LOOKUP_CACHE.write().unwrap();
    cache.entries.clear();
    cache.generation = cache.generation.wrapping_add(1);
}

fn cached_which(exe: &str, search: SearchContext) -> Option<String> {
    let key = (search, exe.to_owned());
    let generation = {
        let cache = LOOKUP_CACHE.read().unwrap();
        if let Some(result) = cache.entries.get(&key) {
            return result.clone();
        }
        cache.generation
    };
    let (search, _) = &key;
    let path = search.path.as_deref();
    let found = match &search.cwd {
        Some(cwd) => which_in(exe, path, cwd).ok(),
        None => which_in_global(exe, path).ok().and_then(|mut results| results.next()),
    };
    let result = found.map(|path| path.to_string_lossy().into_owned());
    let mut cache = LOOKUP_CACHE.write().unwrap();
    // An in-flight search must not repopulate a cache cleared by discovery.
    if cache.generation != generation {
        return result;
    }
    cache.remember(key, result)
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
        }).map_or(Value::Null, Value::String))
    }
}

#[cfg(test)]
mod tests {
    use super::{LookupCache, MAX_CACHED_LOOKUPS, MAX_CACHED_LOOKUP_BYTES, SearchContext, cached_which};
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
        let expected = Some(original.to_string_lossy().into_owned());
        assert_eq!(lookup(first.path()), expected);
        assert_eq!(lookup(second.path()), None);

        fs::rename(&original, &moved).unwrap();
        assert_eq!(lookup(first.path()), expected);
        assert_eq!(lookup(second.path()), None);
    }

    #[test]
    fn bounds_retention_across_search_contexts() {
        let mut cache = LookupCache::default();
        let key = |path: String, exe: String| (SearchContext { path: Some(path.into()), cwd: None, home: None }, exe);
        let large = "a".repeat(MAX_CACHED_LOOKUP_BYTES);
        cache.remember(key(large.clone(), "tool".into()), None);
        cache.remember(key("bin".into(), large.clone()), None);
        assert_eq!(cache.remember(key("bin".into(), "tool".into()), Some(large.clone())), Some(large));
        assert!(cache.entries.is_empty());

        for i in 0..=MAX_CACHED_LOOKUPS {
            cache.remember(key(format!("bin{i}"), "tool".into()), None);
        }
        assert_eq!(cache.entries.len(), MAX_CACHED_LOOKUPS);
        assert!(!cache.entries.contains_key(&key(format!("bin{MAX_CACHED_LOOKUPS}"), "tool".into())));
    }
}
