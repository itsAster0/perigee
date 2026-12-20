//! The `perigee` command-line tools.

#![forbid(unsafe_code)]

mod app;
mod check;
mod descriptor;
pub mod dev;
mod emit;
mod imports;
mod outputs;
mod pack;
mod plugin;
mod test;

use std::path::PathBuf;
use std::process::ExitCode;

use argh::FromArgs;

/// What stopped a command, ready to print.
pub type Result<T> = std::result::Result<T, String>;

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
    Pack(Pack),
    Test(Test),
    Dev(Dev),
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

/// Work with packs.
#[derive(FromArgs)]
#[argh(subcommand, name = "pack")]
struct Pack {
    #[argh(subcommand)]
    command: PackCommand,
}

#[derive(FromArgs)]
#[argh(subcommand)]
enum PackCommand {
    Build(Build),
}

/// Write the bundle that an app ships, with this pack as its entry.
#[derive(FromArgs)]
#[argh(subcommand, name = "build")]
struct Build {
    /// folder with a pack.json
    #[argh(positional)]
    path: PathBuf,
    /// the file to write, usually among the app's assets
    #[argh(option)]
    out: PathBuf,
}

/// Check a pack and run its app's headless tests on it.
#[derive(FromArgs)]
#[argh(subcommand, name = "test")]
struct Test {
    /// folder with a pack.json
    #[argh(positional)]
    path: PathBuf,
}

/// Serve a pack over a debug WebSocket for hot reload and inspection.
#[derive(FromArgs)]
#[argh(subcommand, name = "dev")]
struct Dev {
    /// folder with a pack.json
    #[argh(positional)]
    path: PathBuf,
    /// loopback port to listen on (defaults to 8089)
    #[argh(option, default = "dev::DEFAULT_PORT")]
    port: u16,
    /// validate once, print the result and exit
    #[argh(switch)]
    once: bool,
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
        Command::Pack(Pack {
            command: PackCommand::Build(args),
        }) => pack::build(&args.path, &args.out),
        Command::Test(args) => test::test(&args.path),
        Command::Dev(args) => dev::run(&args.path, args.port, args.once),
    }
}

/// Entry point invoked by the `perigee` binary.
pub fn run_main() -> ExitCode {
    match run(argh::from_env::<Cli>().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
