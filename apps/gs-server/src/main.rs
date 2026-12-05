//! Entry point for the `gs-server` binary.

use clap::Parser;
use gs_server::{Cli, Commands};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Commands::Version => {
            println!("gs-server {}", env!("CARGO_PKG_VERSION"));
        }
        Commands::ConfigValidate => {
            println!("Configuration validation ready (skeleton).");
        }
        Commands::Serve { .. } => {
            tracing_subscriber::fmt::init();
            tracing::info!(version = env!("CARGO_PKG_VERSION"), "gs-server skeleton initialized");
        }
    }
    Ok(())
}
