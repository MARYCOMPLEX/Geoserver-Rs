//! Entry point for the `gs-server` (`geoserver-rs`) binary.

use clap::Parser;
use gs_server::{execute_cli, Cli};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    execute_cli(cli).await
}
