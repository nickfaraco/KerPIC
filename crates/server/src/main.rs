//! `kerpic` — command line entry point (and, from Phase 2, the HTTP server).

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use kerpic_core::layout::Layout;

mod probe_cmd;

#[derive(Parser)]
#[command(version, about = "Fast photo culling and organizing")]
struct Cli {
    /// kerpic home directory (database, cache, inbox/, library/, trash/).
    #[arg(long, env = "KERPIC_HOME", default_value = ".", global = true)]
    home: PathBuf,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create the home layout and database (safe to re-run).
    Init,
    /// Inspect files: format, metadata, hash, preview/thumbnail build, timings.
    Probe {
        /// Files or directories (directories are not searched recursively).
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Write `<name>.preview.jpg` and `<name>.thumb.jpg` into this directory.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Index all roots: hashes, metadata, thumbnails. (Phase 1)
    Scan,
    /// Print duplicate / burst / similar groups. (Phase 1)
    Groups,
    /// Move keepers to library/ and rejects to trash/. (Phase 2)
    Apply {
        /// Print the plan without touching any file.
        #[arg(long)]
        dry_run: bool,
    },
    /// Start the web UI. (Phase 2)
    Serve {
        #[arg(long, default_value = "127.0.0.1:7777")]
        addr: String,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let layout = Layout::new(&cli.home);

    match cli.command {
        Command::Init => {
            layout
                .init()
                .with_context(|| format!("initializing {}", cli.home.display()))?;
            println!("Initialized kerpic home in {}", cli.home.display());
            println!(
                "Copy photos into {}/ and run `kerpic scan`.",
                layout.root(kerpic_core::model::RootKind::Inbox).display()
            );
        }
        Command::Probe { files, out } => probe_cmd::run(&files, out.as_deref())?,
        Command::Scan | Command::Groups | Command::Apply { .. } | Command::Serve { .. } => {
            if !Layout::exists(&cli.home) {
                bail!(
                    "{} is not a kerpic home — run `kerpic init` first",
                    cli.home.display()
                );
            }
            bail!("not implemented yet — see the roadmap in ARCHITECTURE.md");
        }
    }
    Ok(())
}
