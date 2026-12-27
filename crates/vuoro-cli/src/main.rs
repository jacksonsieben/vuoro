//! The headless `vuoro` binary: the CLI and daemon without the app's window,
//! for machines without a desktop. The app binary accepts the same commands.

use clap::{CommandFactory, Parser};
use vuoro::{Cli, init_logging, run};

fn main() -> anyhow::Result<()> {
    init_logging();
    let cli = Cli::parse();
    match cli.cmd {
        Some(cmd) => run(cmd, cli.config),
        None => {
            Cli::command().print_help()?;
            Ok(())
        }
    }
}
