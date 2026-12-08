//! `supertag export` and `supertag import`: a portable copy of a Control Plane database.

use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, BufWriter};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Args;

#[derive(Args)]
pub(crate) struct ExportArgs {
    /// File to write, created owner-only. It must not exist.
    file: PathBuf,
    /// Local state directory whose database to read when SUPERTAG_DATABASE_URL is not set
    /// (default: ~/.supertag or SUPERTAG_STATE_DIR).
    #[arg(long)]
    state_directory: Option<PathBuf>,
}

#[derive(Args)]
pub(crate) struct ImportArgs {
    /// File that supertag export wrote.
    file: PathBuf,
    /// Local state directory whose database to create when SUPERTAG_DATABASE_URL is not set
    /// (default: ~/.supertag or SUPERTAG_STATE_DIR).
    #[arg(long)]
    state_directory: Option<PathBuf>,
}

/// SUPERTAG_DATABASE_URL, otherwise the state directory's SQLite file in `mode`.
fn database(state_directory: Option<PathBuf>, mode: &str) -> Result<String> {
    if let Some(url) = std::env::var("SUPERTAG_DATABASE_URL")
        .ok()
        .map(|url| url.trim().to_owned())
        .filter(|url| !url.is_empty())
    {
        return Ok(url);
    }
    let state = crate::local_config::state_directory(state_directory)?;
    let url = crate::local::sqlite_url(&state.join("runtime.sqlite3"))?;
    Ok(format!(
        "{}?mode={mode}",
        url.strip_suffix("?mode=rw").unwrap_or(&url)
    ))
}

pub(crate) async fn export(args: ExportArgs) -> Result<()> {
    let url = database(args.state_directory, "ro")?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&args.file)
        .with_context(|| format!("create {}", args.file.display()))?;
    let written = async {
        let mut out = BufWriter::new(file);
        let summary = supertag_control_plane::portable::export(&url, &mut out).await?;
        out.into_inner()
            .map_err(|error| error.into_error())?
            .sync_all()?;
        anyhow::Ok(summary)
    }
    .await;
    let summary = match written {
        Ok(summary) => summary,
        Err(error) => {
            let _ = fs::remove_file(&args.file);
            return Err(error);
        }
    };
    outln!(
        "Exported {} rows from {} tables at schema version {} to {}. It holds Task prompts, results, and Auth Key and Operator Token hashes: keep it private. Secrets in the Gateway's credential vault are not in it.",
        summary.rows,
        summary.tables,
        summary.schema_version,
        args.file.display()
    );
    Ok(())
}

pub(crate) async fn import(args: ImportArgs) -> Result<()> {
    let url = database(args.state_directory, "rwc")?;
    let input = BufReader::with_capacity(
        1 << 20,
        File::open(&args.file).with_context(|| format!("open {}", args.file.display()))?,
    );
    let started = std::time::Instant::now();
    let summary = supertag_control_plane::portable::import(&url, input, |step| {
        crate::terminal::write_stderr(&format!(
            "[{:>6.1}s] {step}\n",
            started.elapsed().as_secs_f64()
        ));
    })
    .await
    .with_context(|| format!("import {}", args.file.display()))?;
    outln!(
        "Imported {} rows into {} tables at schema version {}.",
        summary.rows,
        summary.tables,
        summary.schema_version
    );
    Ok(())
}
