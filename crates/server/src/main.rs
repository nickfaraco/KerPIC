//! `kerpic` — command line entry point (and, from Phase 2, the HTTP server).

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use kerpic_core::layout::Layout;

mod apply_cmd;
mod groups_cmd;
mod probe_cmd;
mod scan_cmd;
mod serve;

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
    /// Index inbox/ and library/: hashes, metadata, previews and thumbnails.
    Scan {
        /// Worker threads (default: one per CPU).
        #[arg(long)]
        jobs: Option<usize>,
    },
    /// Print the duplicate and burst groups found by the last scan.
    Groups {
        /// Only this kind of group.
        #[arg(long, value_enum)]
        kind: Option<groups_cmd::KindArg>,
        /// Groups to show per kind.
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Recompute the groups first instead of showing the stored ones.
        #[arg(long)]
        rebuild: bool,
    },
    /// Move keepers into library/YYYY/YYYY-MM-DD/ and rejects into trash/.
    Apply {
        /// Print the plan without touching any file.
        #[arg(long)]
        dry_run: bool,
        /// Undo the most recent apply instead.
        #[arg(long)]
        undo_last: bool,
        /// Don't ask for confirmation.
        #[arg(long, short)]
        yes: bool,
    },
    /// Start the web UI and API.
    Serve {
        /// Address to listen on. Use 0.0.0.0:7777 to allow other devices (no login yet!).
        #[arg(long, default_value = "127.0.0.1:7777")]
        addr: String,
        /// Disk budget for full-resolution zoom renders of HEIC/RAW photos, in MB.
        #[arg(long, default_value_t = 2048)]
        full_cache_mb: u64,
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
        Command::Scan { jobs } => {
            require_home(&cli.home)?;
            scan_cmd::run(&layout, jobs)?;
        }
        Command::Groups {
            kind,
            limit,
            rebuild,
        } => {
            require_home(&cli.home)?;
            groups_cmd::run(&layout, kind, limit, rebuild)?;
        }
        Command::Apply {
            dry_run,
            undo_last,
            yes,
        } => {
            require_home(&cli.home)?;
            apply_cmd::run(&layout, dry_run, undo_last, yes)?;
        }
        Command::Serve {
            addr,
            full_cache_mb,
        } => {
            require_home(&cli.home)?;
            serve::run(layout, &addr, full_cache_mb)?;
        }
    }
    Ok(())
}

fn require_home(home: &std::path::Path) -> Result<()> {
    if !Layout::exists(home) {
        bail!(
            "{} is not a kerpic home — run `kerpic init` first",
            home.display()
        );
    }
    Ok(())
}
