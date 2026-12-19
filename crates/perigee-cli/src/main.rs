//! The `perigee` command.

#![forbid(unsafe_code)]

mod app;
mod check;
mod descriptor;
mod emit;
mod imports;
mod outputs;
mod plugin;

use std::path::PathBuf;
use std::process::ExitCode;

use argh::FromArgs;

/// What stopped a command, ready to print.
type Result<T> = std::result::Result<T, String>;

/// Tools for Perigee apps and plugins.
#[derive(FromArgs)]
struct Cli {
    #[argh(subcommand)]
    command: Command,
}

#[derive(FromArgs)]
#[argh(subcommand)]
enum Command {
    Generate(Generate),
    Check(Check),
}

/// Write the code that follows from a plugin's descriptors or an app's choices.
#[derive(FromArgs)]
#[argh(subcommand, name = "generate")]
struct Generate {
    /// folder with a plugin.json
    #[argh(option)]
    plugin: Option<PathBuf>,
    /// folder with a perigee.json
    #[argh(option)]
    app: Option<PathBuf>,
    /// write somewhere else
    #[argh(option)]
    out: Option<PathBuf>,
    /// change nothing, and fail if anything would change
    #[argh(switch)]
    check: bool,
}

/// Check a pack's generated code and its types.
#[derive(FromArgs)]
#[argh(subcommand, name = "check")]
struct Check {
    /// a pack, or one file in it
    #[argh(positional)]
    path: PathBuf,
}

fn run(command: Command) -> Result<()> {
    match command {
        Command::Generate(args) => {
            let mode = if args.check {
                outputs::Mode::Check
            } else {
                outputs::Mode::Write
            };
            match (&args.plugin, &args.app) {
                (Some(plugin), None) => plugin::generate(plugin, args.out.as_deref(), mode),
                (None, Some(app)) => app::generate(app, args.out.as_deref(), mode),
                _ => Err("pass either --plugin or --app".to_owned()),
            }
        }
        Command::Check(args) => check::check(&args.path),
    }
}

fn main() -> ExitCode {
    match run(argh::from_env::<Cli>().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
