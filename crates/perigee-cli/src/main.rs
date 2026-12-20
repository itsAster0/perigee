//! The `perigee` command.

#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    perigee_cli::run_main()
}
