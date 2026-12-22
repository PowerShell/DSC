// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use clap::{Parser, Subcommand};
use rust_i18n::t;

#[derive(Debug, Parser)]
#[clap(name = "dscecho", version = env!("CARGO_PKG_VERSION"), about = t!("args.about").to_string(), long_about = None, args_conflicts_with_subcommands = true)]
pub struct Args {
    #[clap(short, long, help = t!("args.inputHelp").to_string())]
    pub input: Option<String>,
    #[clap(subcommand)]
    pub subcommand: Option<SubCommand>,
}

#[derive(Debug, Subcommand)]
pub enum SubCommand {
    #[clap(name = "jsonrpc", about = t!("args.jsonrpcAbout").to_string())]
    JsonRpc,
}
