// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use args::{Args, SubCommand};
use clap::{CommandFactory, Parser};
use clap_complete::generate;
use dsc_lib::{progress::{ProgressFormat, clear_terminal_progress_if_active}, settings::{DscSettings, DscSettingsScope, global as global_settings, sources::EnvironmentData}};
use server::start_server;
use rust_i18n::{i18n, t};
use std::{env::set_var, io, process::ExitCode};
use sysinfo::{Process, RefreshKind, System, get_current_pid, ProcessRefreshKind};
use tracing::{error, info, warn, debug};

use crate::util::get_input;

#[cfg(debug_assertions)]
use crossterm::event;
use std::env;

pub mod args;
pub mod resolve;
pub mod resource_command;
pub mod server;
pub mod subcommand;
pub mod tablewriter;
pub mod util;

i18n!("locales", fallback = "en-us");

fn main() -> ExitCode {
    #[cfg(windows)]
    {
        let handle = match std::thread::Builder::new()
            .name("dsc-main".to_string())
            .stack_size(2 * 1024 * 1024) // Default stack is too small on Windows causing overflow
            .spawn(dsc_main)
        {
            Ok(handle) => handle,
            Err(err) => {
                error!("{}", t!("main.failedToSpawnMain", error = err));
                return ExitCode::from(util::EXIT_DSC_ERROR);
            }
        };

        match handle.join() {
            Ok(result) => {
                if let Err(code) = result {
                    return code;
                }
            },
            Err(err) => {
                error!("{}", t!("main.failedToJoinMain", error = err : {:?}));
                return ExitCode::from(util::EXIT_DSC_ERROR);
            }
        }
        ExitCode::from(util::EXIT_SUCCESS)
    }
    #[cfg(not(windows))]
    {
        match dsc_main() {
            Ok(_) => ExitCode::from(util::EXIT_SUCCESS),
            Err(code) => code,
        }
    }
}

fn dsc_main() -> Result<(), ExitCode> {
    #[cfg(debug_assertions)]
    check_debug();

    #[cfg(windows)]
    check_store()?;

    if ctrlc::set_handler(ctrlc_handler).is_err() {
        error!("{}", t!("main.failedCtrlCHandler"));
    }

    let args = Args::parse();

    // Initialize with local settings; reload for global after tracing init
    // to emit messages for settings loading/resolution.
    let mut settings = DscSettings::new_with_command_line((&args).into());
    settings.load();

    util::enable_tracing(settings.resolved());
    let root_span = tracing::trace_span!("root");
    let _root_guard = root_span.enter();
    info!("Trace-level is {:?}", settings.resolved().tracing.level.value);
    debug!("{}: {}", t!("main.usingDscVersion"), env!("CARGO_PKG_VERSION"));

    let mut global_settings = global_settings::get_or_init_with_command_line((&args).into());
    global_settings.load();
    global_settings.resolve_all();
    // if ignoring settings files is set from CLI, we propagate the setting for
    // recursive invocations by defining `DSC_IGNORE_SETTINGS_FILE`. Since the
    // only override for the setting from the environment scope is the CLI,
    // setting the environment variable enables propagation without munging the
    // recursive invocation arguments.
    if global_settings.resolved().ignore_settings_file.scope == DscSettingsScope::CommandLine {
        let value = if global_settings.ignoring_settings_files() { "1" } else { "0" };
        unsafe {
            set_var(EnvironmentData::DSC_IGNORE_SETTINGS_FILE_ENV_VAR, value);
        }
    }
    // Set the DSC_TRACE_LEVEL environment variable for child processes
    unsafe {
        env::set_var(
            EnvironmentData::DSC_TRACE_LEVEL_ENV_VAR,
            global_settings.resolved().tracing.level.value.clone().to_string()
        );
    }
    let progress_format: ProgressFormat = global_settings.resolved().progress_format.value.clone().into();
    drop(global_settings);

    debug!("{}: {}", t!("main.usingDscVersion"), env!("CARGO_PKG_VERSION"));

    match args.subcommand {
        SubCommand::Completer { shell } => {
            info!("{} {:?}", t!("main.generatingCompleter"), shell);
            let mut cmd = Args::command();
            generate(shell, &mut cmd, "dsc", &mut io::stdout());
        },
        SubCommand::Config { subcommand, parameters, parameter, parameters_file, system_root, as_group, as_assert, as_include } => {
            let params = if matches!(subcommand, args::ConfigSubCommand::Resolve { .. }) {
                util::get_static_input(None, parameters_file.as_ref())
            } else {
                get_input(None, parameters_file.as_ref())
            };
            let Ok(params) = params else {
                return Err(ExitCode::from(util::EXIT_INVALID_INPUT));
            };
            let file_params = if params.is_empty() {
                None
            } else {
                Some(params)
            };

            let merged_parameters = match (file_params, parameters) {
                (Some(file_content), Some(inline_content)) => {
                    info!("{}", t!("main.mergingParameters"));
                    match util::merge_parameters(&file_content, &inline_content) {
                        Ok(merged) => Some(merged),
                        Err(err) => {
                            error!("{}: {err}", t!("main.failedMergingParameters"));
                            return Err(ExitCode::from(util::EXIT_INVALID_INPUT))    ;
                        }
                    }
                },
                (Some(file_content), None) => Some(file_content),
                (None, Some(inline_content)) => Some(inline_content),
                (None, None) => None,
            };

            let config_progress_format = if as_group || as_include || as_assert {
                ProgressFormat::None
            } else {
                progress_format
            };
            subcommand::config(&subcommand, (&merged_parameters, &parameter), system_root.as_ref(), &as_group, &as_assert, &as_include, config_progress_format)?;
        },
        SubCommand::Action { subcommand } => {
            subcommand::action(&subcommand, progress_format)?;
        },
        SubCommand::Extension { subcommand } => {
            subcommand::extension(&subcommand, progress_format)?;
        },
        SubCommand::Function { subcommand } => {
            subcommand::function(&subcommand)?;
        },
        SubCommand::Server => {
            if let Err(err) = start_server() {
                error!("{}", t!("main.failedToStartServer", error = err));
                return Err(ExitCode::from(util::EXIT_SERVER_FAILED));
            }
            return Ok(());
        }
        SubCommand::Resource { subcommand } => {
            subcommand::resource(&subcommand, progress_format)?;
        },
        SubCommand::Schema { dsc_type , output_format } => {
            let schema = util::get_schema(dsc_type);
            let json = match serde_json::to_string(&schema) {
                Ok(json) => json,
                Err(err) => {
                    error!("JSON: {err}");
                    return Err(ExitCode::from(util::EXIT_JSON_ERROR));
                }
            };
            util::write_object(&json, output_format.as_ref(), false)?;
        },
    }

    Ok(())
}

fn ctrlc_handler() {
    use std::process::exit;
    clear_terminal_progress_if_active();
    warn!("{}", t!("main.ctrlCReceived"));

    // get process tree for current process and terminate all processes
    let Ok(sys) = System::new_with_specifics(RefreshKind::nothing().with_processes(ProcessRefreshKind::everything())) else {
        error!("{}", t!("main.failedToGetSystem"));
        exit(i32::from(util::EXIT_CTRL_C))
    };
    info!("{}: {}", t!("main.foundProcesses"), sys.processes().len());
    let Ok(current_pid) = get_current_pid() else {
        error!("{}", t!("main.failedToGetPid"));
        exit(i32::from(util::EXIT_CTRL_C));
    };
    info!("{}: {}", t!("main.currentPid"), current_pid);
    let Some(current_process) = sys.process(current_pid) else {
        error!("{}", t!("main.failedToGetProcess"));
        exit(i32::from(util::EXIT_CTRL_C));
    };

    terminate_subprocesses(&sys, current_process);
    exit(i32::from(util::EXIT_CTRL_C));
}

fn terminate_subprocesses(sys: &System, process: &Process) {
    info!("{}: {:?} {}", t!("main.terminatingSubprocess"), process.name(), process.pid());
    for subprocess in sys.processes().values().filter(|p| p.parent().is_some_and(|parent| parent == process.pid())) {
        terminate_subprocesses(sys, subprocess);
    }

    info!("{}: {:?} {}", t!("main.terminatingProcess"), process.name(), process.pid());
    if !process.kill() {
        error!("{}: {:?} {}", t!("main.failedTerminatingProcess"), process.name(), process.pid());
    }
}

#[cfg(debug_assertions)]
fn check_debug() {
    if env::var("DEBUG_DSC").is_ok() {
        eprintln!("attach debugger to pid {} and press a key to continue", std::process::id());
        loop {
            let event = match event::read() {
                Ok(event) => event,
                Err(err) => {
                    eprintln!("Failed to read event: {err}");
                    break;
                }
            };
            if let event::Event::Key(key) = event {
                // workaround bug in 0.26+ https://github.com/crossterm-rs/crossterm/issues/752#issuecomment-1414909095
                if key.kind == event::KeyEventKind::Press {
                    break;
                }
            }
        }
    }
}

// Check if the dsc binary parent process is WinStore.App or Explorer.exe
#[cfg(windows)]
fn check_store() -> Result<(), ExitCode> {
    use std::io::Read;

    let Ok(sys) = System::new_with_specifics(RefreshKind::nothing().with_processes(ProcessRefreshKind::everything())) else {
        warn!("{}", t!("main.failedToGetSystem"));
        return Ok(());
    };

    // get current process
    let Ok(current_pid) = get_current_pid() else {
        return Ok(());
    };

    // get parent process
    let Some(current_process) = sys.process(current_pid) else {
        return Ok(());
    };
    let Some(parent_process_pid) = current_process.parent() else {
        return Ok(());
    };
    let Some(parent_process) = sys.process(parent_process_pid) else {
        return Ok(());
    };

    // MS Store runs app using `sihost.exe`
    if parent_process.name().eq_ignore_ascii_case("sihost.exe") || parent_process.name().eq_ignore_ascii_case("explorer.exe") {
        eprintln!("{}", t!("main.storeMessage"));
        // wait for keypress
        let _ = io::stdin().read(&mut [0u8]).unwrap();
        return Err(ExitCode::from(util::EXIT_INVALID_ARGS));
    }

    Ok(())
}
