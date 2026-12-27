// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

pub use dsc_lib::configure::include::Include;
use std::path::PathBuf;

use crate::util::DSC_CONFIG_ROOT;

pub fn get_contents(input: &str) -> Result<(Option<String>, String), String> {
    let base = match std::env::var(DSC_CONFIG_ROOT) {
        Ok(root) => PathBuf::from(root),
        Err(_) => std::env::current_dir().map_err(|err| err.to_string())?,
    };
    dsc_lib::configure::include::get_contents_redacted(input, &base)
}
