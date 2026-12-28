mod addons;
mod calendar;
mod cli;
mod client;
mod compare;
mod error;
mod fares;
mod network;
mod prices;
mod report;
mod state;

use clap::{Parser, error::ErrorKind};
use serde_json::json;
use std::{io, process::ExitCode};

use crate::{cli::Cli, error::Error};

const SCHEMA: u8 = 1;

fn fail(error: Error, json: bool) -> ExitCode {
    if json {
        eprintln!("{}", json!({"schema_version":SCHEMA,"error":error}));
    } else {
        if let Some(stage) = error.stage {
            eprint!("[{stage}] ");
        }
        if let Some(status) = error.http_status {
            eprint!("HTTP {status}. ");
        }
        eprintln!("{}", error.message);
    }
    ExitCode::from(error.code)
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            let _ = err.print();
            return ExitCode::SUCCESS;
        }
        Err(err) if std::env::args_os().any(|s| s == "--json") => {
            let message = match err.kind() {
                ErrorKind::ArgumentConflict => {
                    "Conflicting arguments. Use --sailing ID or --ship NAME --date YYYY-MM-DD."
                }
                ErrorKind::MissingRequiredArgument => {
                    "Missing a required argument. Check the command with --help."
                }
                _ => {
                    "Invalid command or option. Run the command with --help for accepted arguments."
                }
            };
            return fail(Error::usage(message), true);
        }
        Err(err) => {
            let _ = err.print();
            return ExitCode::from(64);
        }
    };
    let mut report = match cli.command.run(cli.dry_run) {
        Ok(out) => out,
        Err(err) => return fail(err, cli.json),
    };
    report.data["schema_version"] = json!(SCHEMA);
    report.data["command"] = json!(cli.command.name());
    match report.deliver(io::stdout().lock(), cli.json) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => fail(error, cli.json),
    }
}

#[cfg(test)]
mod fixtures;
