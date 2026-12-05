// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use crate::DscError;
use crate::types::FullyQualifiedTypeName;

use clap::ValueEnum;
use indicatif::ProgressStyle;
use rust_i18n::t;
use serde::Serialize;
use serde_json::Value;
use std::io::{IsTerminal, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tracing_indicatif::span_ext::IndicatifSpanExt;
use tracing::{trace, warn_span};
use tracing::span::Span;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ProgressFormat {
    /// If interactive, use a progress bar and OSC 9;4 terminal progress. If not interactive, no progress is shown.
    Default,
    /// No progress is shown.
    None,
    /// Show progress as JSON.
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Osc94State {
    Remove,
    Normal(u8),
    Error(u8),
    Indeterminate,
}

impl Osc94State {
    fn format_sequence(self) -> String {
        match self {
            Self::Remove => "\x1b]9;4;0\x07".to_string(),
            Self::Normal(progress) => format!("\x1b]9;4;1;{}\x07", progress.min(100)),
            Self::Error(progress) => format!("\x1b]9;4;2;{}\x07", progress.min(100)),
            Self::Indeterminate => "\x1b]9;4;3\x07".to_string(),
        }
    }
}

trait Osc94Writer: Send + std::fmt::Debug {
    fn write_sequence(&mut self, seq: &str);
}

#[derive(Debug)]
struct StderrOsc94Writer;

impl Osc94Writer for StderrOsc94Writer {
    fn write_sequence(&mut self, seq: &str) {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(seq.as_bytes());
        let _ = stderr.flush();
    }
}

static NEXT_OSC94_BAR_ID: AtomicU64 = AtomicU64::new(1);
static OSC94_HUB: LazyLock<Arc<Mutex<Osc94Hub>>> = LazyLock::new(|| {
    Arc::new(Mutex::new(Osc94Hub::new(Box::new(StderrOsc94Writer))))
});

#[derive(Debug)]
struct Osc94Hub {
    active_owner: u64,
    shutting_down: bool,
    last_state: Option<Osc94State>,
    writer: Box<dyn Osc94Writer>,
}

impl Osc94Hub {
    fn new(writer: Box<dyn Osc94Writer>) -> Self {
        Self {
            active_owner: 0,
            shutting_down: false,
            last_state: None,
            writer,
        }
    }

    fn write_if_changed(&mut self, state: Osc94State) {
        if self.last_state == Some(state) {
            return;
        }
        let seq = state.format_sequence();
        self.writer.write_sequence(&seq);
        self.last_state = Some(state);
    }

    fn shutdown(&mut self) {
        self.shutting_down = true;
        if self.active_owner != 0 {
            self.write_if_changed(Osc94State::Remove);
            self.active_owner = 0;
        }
    }
}

#[derive(Debug)]
struct Osc94Controller {
    owner_id: u64,
    hub: Arc<Mutex<Osc94Hub>>,
}

impl Osc94Controller {
    fn new(initial_state: Osc94State, hub: Arc<Mutex<Osc94Hub>>) -> Self {
        let owner_id = {
            let mut guard = hub.lock().unwrap();
            if guard.shutting_down || guard.active_owner != 0 {
                0
            } else {
                let id = NEXT_OSC94_BAR_ID.fetch_add(1, Ordering::Relaxed);
                guard.active_owner = id;
                guard.write_if_changed(initial_state);
                id
            }
        };
        Self { owner_id, hub }
    }

    fn emit(&self, state: Osc94State) {
        if self.owner_id == 0 {
            return;
        }
        let mut guard = self.hub.lock().unwrap();
        if guard.shutting_down || guard.active_owner != self.owner_id {
            return;
        }
        guard.write_if_changed(state);
    }
}

impl Drop for Osc94Controller {
    fn drop(&mut self) {
        if self.owner_id == 0 {
            return;
        }
        if let Ok(mut guard) = self.hub.lock()
            && guard.active_owner == self.owner_id
        {
            if !guard.shutting_down {
                guard.write_if_changed(Osc94State::Remove);
            }
            guard.active_owner = 0;
        }
    }
}

/// Clears any active OSC 9;4 terminal progress indicator on `stderr` and
/// prevents further OSC 9;4 ownership or emission during process shutdown.
///
/// Intended for signal handlers (such as Ctrl-C) that exit the process without
/// running Rust destructors.
pub fn clear_terminal_progress_if_active() {
    if let Ok(mut guard) = OSC94_HUB.lock() {
        guard.shutdown();
    }
}

fn should_emit_osc94(format: ProgressFormat) -> bool {
    format == ProgressFormat::Default
        && std::io::stderr().is_terminal()
        && std::env::var("TERM").ok().as_deref() != Some("dumb")
}

#[cfg(windows)]
fn enable_virtual_terminal_stderr() {
    use windows::Win32::System::Console::{
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE,
        SetConsoleMode,
    };

    if !std::io::stderr().is_terminal() {
        return;
    }

    unsafe {
        let Ok(handle) = GetStdHandle(STD_ERROR_HANDLE) else {
            return;
        };
        let mut mode = windows::Win32::System::Console::CONSOLE_MODE::default();
        if GetConsoleMode(handle, &mut mode).is_ok()
            && (mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING) != ENABLE_VIRTUAL_TERMINAL_PROCESSING
        {
            let _ = SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
    }
}

#[cfg(not(windows))]
fn enable_virtual_terminal_stderr() {}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn fraction_to_percentage(ratio: f64) -> u8 {
    (ratio.clamp(0.0, 1.0) * 100.0).round() as u8
}

#[allow(clippy::cast_precision_loss)]
fn compute_osc94_state(
    completed_items: u64,
    total_items: u64,
    resource_progress: Option<&ResourceProgress>,
    has_failure: bool,
) -> Osc94State {
    let percentage = if total_items == 0 {
        if let Some(ResourceProgress {
            completed: Some(completed),
            total: Some(total),
        }) = resource_progress
            && *total > 0.0
        {
            Some(fraction_to_percentage(*completed / *total))
        } else {
            None
        }
    } else {
        let sub = match resource_progress {
            Some(ResourceProgress {
                completed: Some(completed),
                total: Some(total),
            }) if *total > 0.0 => (*completed / *total).clamp(0.0, 1.0),
            _ => 0.0,
        };
        let ratio = (completed_items as f64 + sub) / total_items as f64;
        Some(fraction_to_percentage(ratio))
    };

    match (has_failure, percentage) {
        (true, Some(pct)) => Osc94State::Error(pct),
        (true, None) => Osc94State::Error(0),
        (false, Some(pct)) => Osc94State::Normal(pct),
        (false, None) => Osc94State::Indeterminate,
    }
}

#[derive(Default, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub message: String,
    pub exit_code: i32,
}

impl Failure {
    /// Construct failure metadata from a [`DscError`], preserving resource exit
    /// codes when available and falling back to `fallback_exit_code` otherwise.
    #[must_use]
    pub fn from_error(err: &DscError, fallback_exit_code: i32) -> Self {
        match err {
            DscError::JsonRpc { code, message, .. } => Self {
                message: message.clone(),
                exit_code: *code,
            },
            DscError::Command(_, exit_code, reason)
            | DscError::CommandExit(_, exit_code, reason)
            | DscError::CommandExitFromManifest(_, exit_code, reason) => Self {
                message: if reason.trim().is_empty() {
                    err.to_string()
                } else {
                    reason.trim_end().to_string()
                },
                exit_code: *exit_code,
            },
            _ => Self {
                message: err.to_string(),
                exit_code: fallback_exit_code,
            },
        }
    }
}

#[derive(Default, Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_progress: Option<ResourceProgress>,
    /// The unique identifier for the operation.
    pub id: String,
    /// The activity being performed.
    pub activity: Option<String>,
    /// The total number of items to process.
    pub total_items: u64,
    /// The number of items processed.
    pub completed_items: u64,
    /// The status of the operation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// The number of seconds remaining in the operation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds_remaining: Option<u64>,
    /// The name of the resource being operated on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_name: Option<String>,
    /// The type of the resource being operated on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resource_type: Option<FullyQualifiedTypeName>,
    /// The result of the operation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Failure information.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
}

impl Progress {
    #[must_use]
    pub fn new(total_items: u64) -> Progress {
        Progress {
            id: Uuid::new_v4().to_string(),
            total_items,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProgressBar {
    shared: Arc<Mutex<Progress>>,
    progress_value: Progress,
    console_bar: Span,
    format: ProgressFormat,
    osc94: Option<Arc<Osc94Controller>>,
}

impl ProgressBar {

    /// Create a `ProgressBar` object to update progress
    ///
    /// # Arguments
    ///
    /// * `total_items` - Total number of steps to complete. Use `0` if unknown/indeterminate.
    /// * `format` - The `ProgressFormat` to render.
    ///
    /// # Returns
    ///
    /// A `ProgressBar` object to update progress
    ///
    /// # Errors
    ///
    /// Fails if progress style for console rendering can't be set.
    ///
    pub fn new(total_items: u64, format: ProgressFormat) -> Result<ProgressBar, DscError> {
        let osc94 = if should_emit_osc94(format) {
            enable_virtual_terminal_stderr();
            let initial_state = compute_osc94_state(0, total_items, None, false);
            Some(Arc::new(Osc94Controller::new(
                initial_state,
                Arc::clone(&OSC94_HUB),
            )))
        } else {
            None
        };

        Self::new_with_osc94(total_items, format, osc94)
    }

    fn new_with_osc94(
        total_items: u64,
        format: ProgressFormat,
        osc94: Option<Arc<Osc94Controller>>,
    ) -> Result<ProgressBar, DscError> {
        let bar = warn_span!("");
        if format == ProgressFormat::Default {
            bar.pb_set_style(&ProgressStyle::with_template(
                "{spinner:.green} [{elapsed_precise:.cyan}] [{bar:40.cyan/blue}] {pos:>7}/{len:7} {msg:.yellow}"
            )?);
            bar.pb_set_length(total_items);
            let _guard = bar.enter();
        }

        let progress_value = Progress::new(total_items);
        Ok(ProgressBar {
            shared: Arc::new(Mutex::new(progress_value.clone())),
            progress_value,
            console_bar: bar,
            format,
            osc94,
        })
    }

    /// Return the configured [`ProgressFormat`] for this progress bar.
    #[must_use]
    pub fn format(&self) -> ProgressFormat {
        self.format
    }

    /// Increment the progress bar by the specified amount and write the progress
    ///
    /// # Arguments
    ///
    /// * `delta` - The amount to increment the progress bar by
    ///
    pub fn write_increment(&mut self, delta: u64) {
        self.progress_value.resource_progress = None;
        if self.format == ProgressFormat::None {
            return;
        }

        self.progress_value.completed_items += delta;
        *self.shared.lock().unwrap() = self.progress_value.clone();
        match self.format {
            ProgressFormat::Json => self.write_json(),
            ProgressFormat::Default => {
                self.console_bar.pb_inc(delta);
                self.emit_osc94();
            },
            ProgressFormat::None => {},
        }
    }

    /// Set the resource being operated on
    ///
    /// # Arguments
    ///
    /// * `name` - The name of the resource being operated on
    /// * `resource_type` - The type of the resource being operated on
    ///
    pub fn set_resource(&mut self, name: &str, resource_type: &FullyQualifiedTypeName) {
        self.progress_value.resource_progress = None;
        self.progress_value.resource_name = Some(name.to_string());
        self.progress_value.resource_type = Some(resource_type.clone());
        self.progress_value.result = None;
        self.progress_value.failure = None;
        *self.shared.lock().unwrap() = self.progress_value.clone();
    }

    /// Set the result of the operation. This will clear any error.
    ///
    /// # Arguments
    ///
    /// * `result` - The result of the operation
    ///
    pub fn set_result(&mut self, result: &Value) {
        self.progress_value.failure = None;
        if self.format != ProgressFormat::Json {
            self.progress_value.result = None;
            return;
        }
        self.progress_value.result = Some(result.clone());
        *self.shared.lock().unwrap() = self.progress_value.clone();
    }

    /// Indicate that the operation failed.  This will clear any result.
    ///
    pub fn set_failure(&mut self, failure: Option<Failure>) {
        self.progress_value.result = None;
        self.progress_value.failure = failure;
        *self.shared.lock().unwrap() = self.progress_value.clone();
        self.emit_osc94();
    }

    /// Record a failure and immediately emit a progress update (JSON record or OSC 9;4 error state).
    pub fn write_failure(&mut self, failure: Option<Failure>) {
        self.progress_value.resource_progress = None;
        self.progress_value.result = None;
        self.progress_value.failure = failure;
        *self.shared.lock().unwrap() = self.progress_value.clone();
        match self.format {
            ProgressFormat::Json => self.write_json(),
            ProgressFormat::Default => self.emit_osc94(),
            ProgressFormat::None => {},
        }
    }

    /// Set the status of the operation and write the progress
    ///
    /// # Arguments
    ///
    /// * `activity` - The status of the operation
    ///
    pub fn write_activity(&mut self, activity: &str) {
        self.progress_value.activity = Some(activity.to_string());
        *self.shared.lock().unwrap() = self.progress_value.clone();
        match self.format {
            ProgressFormat::Json => {
                self.write_json();
            },
            ProgressFormat::Default => {
                self.console_bar.pb_set_message(activity);
                self.emit_osc94();
            },
            ProgressFormat::None => {}
        }
    }

    /// Set the number of total items to complete
    ///
    /// # Arguments
    ///
    /// * `len` - The number of total items to complete
    ///
    pub fn set_total_items(&mut self, len: u64) {
        self.progress_value.total_items = len;
        *self.shared.lock().unwrap() = self.progress_value.clone();
        match self.format {
            ProgressFormat::Default => {
                self.console_bar.pb_set_length(len);
                self.emit_osc94();
            },
            ProgressFormat::Json | ProgressFormat::None => {}
        }
    }

    fn emit_osc94(&self) {
        if let Some(osc94) = &self.osc94 {
            let state = compute_osc94_state(
                self.progress_value.completed_items,
                self.progress_value.total_items,
                self.progress_value.resource_progress.as_ref(),
                self.progress_value.failure.is_some(),
            );
            osc94.emit(state);
        }
    }

    fn write_json(&mut self) {
        *self.shared.lock().unwrap() = self.progress_value.clone();
        if let Ok(json) = serde_json::to_string(&self.progress_value) {
            eprintln!("{json}");
        } else {
            trace!("{}", t!("progress.failedToSerialize", json = self.progress_value : {:?}));
        }

    }

    pub(crate) fn write_resource_progress(&self, message: Option<&str>, numbers: Option<ResourceProgress>) {
        let value = {
            let mut shared = self.shared.lock().unwrap();
            let merged_numbers = match numbers {
                Some(mut incoming) => {
                    if let Some(previous) = &shared.resource_progress {
                        if incoming.completed.is_none() {
                            incoming.completed = previous.completed;
                        }
                        if incoming.total.is_none() {
                            incoming.total = previous.total;
                        }
                    }
                    shared.resource_progress = Some(incoming.clone());
                    Some(incoming)
                },
                None if message.is_none() => {
                    shared.resource_progress = None;
                    None
                },
                None => shared.resource_progress.clone(),
            };
            let mut snapshot = shared.clone();
            if let Some(message) = message {
                snapshot.activity = Some(format!("{}: {message}", snapshot.activity.as_deref().unwrap_or_default()));
            }
            snapshot.resource_progress = merged_numbers;
            snapshot
        };
        match self.format {
            ProgressFormat::Json => match serde_json::to_string(&value) {
                Ok(json) => eprintln!("{json}"),
                Err(err) => tracing::error!("{err}"),
            },
            ProgressFormat::Default => {
                let mut activity = value.activity.unwrap_or_default();
                if let Some(numbers) = &value.resource_progress
                    && let Some(completed) = numbers.completed {
                        activity.push_str(&format!(" ({completed}"));
                        if let Some(total) = numbers.total {
                            activity.push_str(&format!("/{total}"));
                        }
                        activity.push(')');
                }
                self.console_bar.pb_set_message(&activity);
                if let Some(osc94) = &self.osc94 {
                    let state = compute_osc94_state(
                        value.completed_items,
                        value.total_items,
                        value.resource_progress.as_ref(),
                        value.failure.is_some(),
                    );
                    osc94.emit(state);
                }
            },
            ProgressFormat::None => {},
        }
    }
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct ResourceProgress {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone)]
    struct BufferOsc94Writer(Arc<Mutex<String>>);

    impl Osc94Writer for BufferOsc94Writer {
        fn write_sequence(&mut self, seq: &str) {
            self.0.lock().unwrap().push_str(seq);
        }
    }

    fn test_hub() -> (Arc<Mutex<Osc94Hub>>, Arc<Mutex<String>>) {
        let buffer = Arc::new(Mutex::new(String::new()));
        let hub = Arc::new(Mutex::new(Osc94Hub::new(Box::new(BufferOsc94Writer(Arc::clone(&buffer))))));
        (hub, buffer)
    }

    fn test_progress_bar_with_hub(total_items: u64, hub: Arc<Mutex<Osc94Hub>>) -> ProgressBar {
        let initial_state = compute_osc94_state(0, total_items, None, false);
        let controller = Arc::new(Osc94Controller::new(initial_state, hub));
        ProgressBar::new_with_osc94(total_items, ProgressFormat::Default, Some(controller)).unwrap()
    }

    fn test_progress_bar(total_items: u64) -> (ProgressBar, Arc<Mutex<String>>, Arc<Mutex<Osc94Hub>>) {
        let (hub, buffer) = test_hub();
        let bar = test_progress_bar_with_hub(total_items, Arc::clone(&hub));
        (bar, buffer, hub)
    }

    #[test]
    fn determinate_progress_emits_percentages_and_clears_on_drop() {
        let (mut bar, buffer, _) = test_progress_bar(2);
        bar.write_activity("First");
        bar.write_increment(1);
        bar.write_activity("Second");
        bar.write_increment(1);
        drop(bar);

        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;1;0\x07\x1b]9;4;1;50\x07\x1b]9;4;1;100\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn indeterminate_progress_emits_state_3_and_clears_on_drop() {
        let (mut bar, buffer, _) = test_progress_bar(0);
        bar.write_activity("Working");
        bar.write_resource_progress(
            Some("Halfway"),
            Some(ResourceProgress {
                completed: Some(0.5),
                total: Some(1.0),
            }),
        );
        bar.write_resource_progress(None, None);
        drop(bar);

        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;3\x07\x1b]9;4;1;50\x07\x1b]9;4;3\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn partial_resource_progress_retains_total_until_request_ends() {
        let (mut bar, buffer, _) = test_progress_bar(2);
        bar.write_resource_progress(
            Some("Step 1"),
            Some(ResourceProgress {
                completed: Some(1.0),
                total: Some(4.0),
            }),
        );
        bar.write_resource_progress(
            Some("Step 2"),
            Some(ResourceProgress {
                completed: Some(2.0),
                total: None,
            }),
        );
        bar.write_resource_progress(Some("Message only"), None);
        bar.write_resource_progress(None, None);
        bar.write_increment(1);
        drop(bar);

        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;1;0\x07\x1b]9;4;1;13\x07\x1b]9;4;1;25\x07\x1b]9;4;1;0\x07\x1b]9;4;1;50\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn fractional_resource_progress_blends_with_outer_items() {
        let (mut bar, buffer, _) = test_progress_bar(2);
        bar.write_resource_progress(
            Some("Substep"),
            Some(ResourceProgress {
                completed: Some(0.5),
                total: Some(1.0),
            }),
        );
        bar.write_increment(1);
        drop(bar);

        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;1;0\x07\x1b]9;4;1;25\x07\x1b]9;4;1;50\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn failure_emits_error_state_and_clears_on_drop() {
        let (mut bar, buffer, _) = test_progress_bar(2);
        bar.write_increment(1);
        bar.set_failure(Some(Failure {
            message: "boom".to_string(),
            exit_code: 1,
        }));
        bar.write_increment(1);
        drop(bar);

        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;1;0\x07\x1b]9;4;1;50\x07\x1b]9;4;2;50\x07\x1b]9;4;2;100\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn write_failure_emits_osc94_error_and_clears_on_drop() {
        let (mut bar, buffer, _) = test_progress_bar(0);
        bar.write_failure(Some(Failure {
            message: "boom".to_string(),
            exit_code: 2,
        }));
        drop(bar);

        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;3\x07\x1b]9;4;2;0\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn clones_only_clear_when_last_clone_drops() {
        let (mut bar, buffer, _) = test_progress_bar(2);
        let cloned = bar.clone();
        bar.write_increment(1);
        drop(cloned);
        assert_eq!(*buffer.lock().unwrap(), "\x1b]9;4;1;0\x07\x1b]9;4;1;50\x07");

        drop(bar);
        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;1;0\x07\x1b]9;4;1;50\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn nested_progress_bar_does_not_overwrite_or_clear_outer_bar() {
        let (mut outer, buffer, hub) = test_progress_bar(2);
        let mut inner = test_progress_bar_with_hub(1, Arc::clone(&hub));
        inner.write_activity("Inner");
        inner.write_increment(1);
        drop(inner);

        assert_eq!(*buffer.lock().unwrap(), "\x1b]9;4;1;0\x07");
        outer.write_increment(1);
        drop(outer);
        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;1;0\x07\x1b]9;4;1;50\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn set_total_items_updates_percentage_calculation() {
        let (mut bar, buffer, _) = test_progress_bar(0);
        bar.set_total_items(4);
        bar.write_increment(1);
        drop(bar);

        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;3\x07\x1b]9;4;1;0\x07\x1b]9;4;1;25\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn shutdown_blocks_subsequent_emissions_and_new_owners() {
        let (mut bar, buffer, hub) = test_progress_bar(2);
        bar.write_increment(1);
        hub.lock().unwrap().shutdown();

        bar.write_increment(1);
        let mut late_bar = test_progress_bar_with_hub(2, Arc::clone(&hub));
        late_bar.write_increment(1);
        drop(late_bar);
        drop(bar);

        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;1;0\x07\x1b]9;4;1;50\x07\x1b]9;4;0\x07"
        );
    }

    #[test]
    fn set_result_skips_storage_when_not_json() {
        let (mut bar, _, _) = test_progress_bar(1);
        bar.set_result(&serde_json::json!({"large": "payload"}));
        assert!(bar.progress_value.result.is_none());
        assert!(bar.shared.lock().unwrap().result.is_none());

        let mut json_bar = ProgressBar::new(1, ProgressFormat::Json).unwrap();
        json_bar.set_result(&serde_json::json!({"large": "payload"}));
        assert!(json_bar.progress_value.result.is_some());
        assert!(json_bar.shared.lock().unwrap().result.is_some());
    }

    #[test]
    fn failure_from_error_preserves_exit_codes_and_falls_back() {
        let cmd = DscError::Command("tool".to_string(), 7, "boom\n".to_string());
        let cmd_failure = Failure::from_error(&cmd, 2);
        assert_eq!(cmd_failure.exit_code, 7);
        assert_eq!(cmd_failure.message, "boom");

        let cmd_empty = DscError::Command("tool".to_string(), 9, "   ".to_string());
        let cmd_empty_failure = Failure::from_error(&cmd_empty, 2);
        assert_eq!(cmd_empty_failure.exit_code, 9);
        assert!(!cmd_empty_failure.message.is_empty());

        let rpc = DscError::JsonRpc {
            resource: "Test/Rpc".to_string(),
            code: -32001,
            message: "rpc err".to_string(),
            data: None,
        };
        let rpc_failure = Failure::from_error(&rpc, 2);
        assert_eq!(rpc_failure.exit_code, -32001);
        assert_eq!(rpc_failure.message, "rpc err");

        let op = DscError::Operation("timed out".to_string());
        let op_failure = Failure::from_error(&op, 2);
        assert_eq!(op_failure.exit_code, 2);
        assert!(op_failure.message.contains("timed out"));

        let (mut bar, buffer, _) = test_progress_bar(1);
        bar.set_failure(Some(op_failure));
        bar.write_increment(1);
        drop(bar);
        assert_eq!(
            *buffer.lock().unwrap(),
            "\x1b]9;4;1;0\x07\x1b]9;4;2;0\x07\x1b]9;4;2;100\x07\x1b]9;4;0\x07"
        );
    }
}
