//! The `perigee` command-line tools.

#![forbid(unsafe_code)]

mod app;
mod build;
mod check;
mod descriptor;
pub mod dev;
mod doctor;
mod emit;
mod imports;
mod outputs;
mod pack;
mod plugin;
mod scaffold;
mod test;
mod tune;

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
    New(New),
    Init(Init),
    Build(Build),
    Run(Run),
    Doctor(Doctor),
    Generate(Generate),
    Check(Check),
    Pack(Pack),
    Test(Test),
    Dev(Dev),
}

/// Create a new Perigee application in a fresh directory.
#[derive(FromArgs)]
#[argh(subcommand, name = "new")]
struct New {
    /// lowercase app identifier (e.g. `my-app`)
    #[argh(positional)]
    name: String,
    /// directory to create (defaults to `./<name>`)
    #[argh(option)]
    dir: Option<PathBuf>,
    /// android renderer: `view` (default) or `compose`
    #[argh(option)]
    renderer: Option<String>,
    /// skip scaffolding the Android host
    #[argh(switch)]
    no_android: bool,
    /// skip scaffolding the iOS host
    #[argh(switch)]
    no_ios: bool,
    /// explicit path to the Perigee repository root
    #[argh(option)]
    perigee_root: Option<PathBuf>,
}

/// Initialize a Perigee application in an existing directory.
#[derive(FromArgs)]
#[argh(subcommand, name = "init")]
struct Init {
    /// directory to initialize (defaults to `.`)
    #[argh(option)]
    dir: Option<PathBuf>,
    /// lowercase app identifier (defaults to directory name)
    #[argh(option)]
    name: Option<String>,
    /// android renderer: `view` (default) or `compose`
    #[argh(option)]
    renderer: Option<String>,
    /// skip scaffolding the Android host
    #[argh(switch)]
    no_android: bool,
    /// skip scaffolding the iOS host
    #[argh(switch)]
    no_ios: bool,
    /// explicit path to the Perigee repository root
    #[argh(option)]
    perigee_root: Option<PathBuf>,
}

/// Build an app's packs, native bridge, and platform host artifacts.
#[derive(FromArgs)]
#[argh(subcommand, name = "build")]
struct Build {
    /// folder with a perigee.json (defaults to `.`)
    #[argh(positional)]
    app: Option<PathBuf>,
    /// platform to build: `android`, `ios`, or `all` (default)
    #[argh(option)]
    platform: Option<String>,
    /// build release artifacts and enforce release hygiene
    #[argh(switch)]
    release: bool,
    /// override Android renderer host: `view` or `compose`
    #[argh(option)]
    renderer: Option<String>,
    /// set a number for this build, such as limits.turn_ms=400 or insights.detail_rate=1
    #[argh(option)]
    tune: Vec<String>,
    /// skip rebuilding the Rust/BoltFFI native bridge
    #[argh(switch)]
    skip_bridge: bool,
    /// output directory for packaged artifacts
    #[argh(option)]
    out: Option<PathBuf>,
    /// print the resolved build plan without invoking external tools
    #[argh(switch)]
    dry_run: bool,
}

/// Build, install, and launch an app on an Android emulator or iOS simulator.
#[derive(FromArgs)]
#[argh(subcommand, name = "run")]
struct Run {
    /// target platform: `android` or `ios`
    #[argh(positional)]
    platform: String,
    /// folder with a perigee.json (defaults to `.`)
    #[argh(positional)]
    app: Option<PathBuf>,
    /// build and run the release variant
    #[argh(switch)]
    release: bool,
    /// override Android renderer host: `view` or `compose`
    #[argh(option)]
    renderer: Option<String>,
    /// set a number for this build, such as limits.turn_ms=400 or insights.detail_rate=1
    #[argh(option)]
    tune: Vec<String>,
    /// skip building and launch existing artifacts
    #[argh(switch)]
    no_build: bool,
    /// skip rebuilding the Rust/BoltFFI native bridge
    #[argh(switch)]
    skip_bridge: bool,
    /// emulator serial (`emulator-*`) or iOS simulator UDID
    #[argh(option)]
    device: Option<String>,
    /// print the build, install, and launch plan without running tools
    #[argh(switch)]
    dry_run: bool,
}

/// Check installed toolchains, SDKs, emulators, and simulators.
#[derive(FromArgs)]
#[argh(subcommand, name = "doctor")]
struct Doctor {
    /// scope checks to `all` (default), `android`, or `ios`
    #[argh(option)]
    platform: Option<String>,
    /// emit machine-readable JSON
    #[argh(switch)]
    json: bool,
    /// treat warnings as failures
    #[argh(switch)]
    strict: bool,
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
    Build(PackBuild),
}

/// Write the bundle that an app ships, with this pack as its entry.
#[derive(FromArgs)]
#[argh(subcommand, name = "build")]
struct PackBuild {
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
        Command::New(args) => scaffold::new_app(scaffold::NewOptions {
            name: args.name,
            dir: args.dir,
            renderer: args.renderer,
            no_android: args.no_android,
            no_ios: args.no_ios,
            perigee_root: args.perigee_root,
        }),
        Command::Init(args) => scaffold::init_app(scaffold::InitOptions {
            dir: args.dir,
            name: args.name,
            renderer: args.renderer,
            no_android: args.no_android,
            no_ios: args.no_ios,
            perigee_root: args.perigee_root,
        }),
        Command::Build(args) => build::build(build::BuildOptions {
            app: args.app,
            platform: args.platform,
            release: args.release,
            renderer: args.renderer,
            tune: args.tune,
            skip_bridge: args.skip_bridge,
            out: args.out,
            dry_run: args.dry_run,
        }),
        Command::Run(args) => build::run(build::RunOptions {
            platform: args.platform,
            app: args.app,
            release: args.release,
            renderer: args.renderer,
            tune: args.tune,
            no_build: args.no_build,
            skip_bridge: args.skip_bridge,
            device: args.device,
            dry_run: args.dry_run,
        }),
        Command::Doctor(args) => doctor::run(doctor::DoctorOptions {
            platform: args.platform,
            json: args.json,
            strict: args.strict,
        }),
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
            if !message.is_empty() {
                eprintln!("{message}");
            }
            ExitCode::FAILURE
        }
    }
}
