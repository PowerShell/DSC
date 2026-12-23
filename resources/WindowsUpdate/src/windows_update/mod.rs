// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

mod types;
mod get;
mod set;
mod export;

pub use get::handle_get;
pub use set::handle_set;
pub use export::handle_export;

use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

/// Balances COM initialization on every return path, including early errors.
pub(crate) struct ComGuard(bool);

impl ComGuard {
    pub(crate) fn new() -> Self {
        Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}
