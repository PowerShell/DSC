// Copyright (c) Microsoft Corporation.
// Licensed under the MIT License.

use clap::Parser;
use rust_i18n::t;

#[derive(Debug, Parser)]
#[clap(name = "dscecho", version, about = "Debugging helper resource that echos the input.", long_about = None, args_conflicts_with_subcommands = true)]
pub struct Args {
    #[clap(short, long, help = "The input to the echo command as JSON.  If no input is provided the JSON schema for the input is returned.")]
    pub input: Option<String>,
    #[command(subcommand)]
    pub subcommand: Option<Subcommand>,
}

#[derive(Debug, clap::Subcommand)]
pub enum Subcommand {
    #[command(about = t!("args.jsonrpcAbout").to_string())]
    Jsonrpc,
}
