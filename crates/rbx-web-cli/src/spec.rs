//! The `spec` and `patch` commands: which document this build carries, and what corrects it.

use std::io::Write;

use clap::{Args, Subcommand};
use rbx_web::overlay::LoadedSpec;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

#[derive(Debug, Args)]
pub(crate) struct SpecArgs {
    #[command(subcommand)]
    command: SpecCommand,
}

#[derive(Debug, Subcommand)]
enum SpecCommand {
    /// Show the pinned Roblox API document and how many patches correct it.
    Status {
        /// Print JSON.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Args)]
pub(crate) struct PatchArgs {
    #[command(subcommand)]
    command: PatchCommand,
}

#[derive(Debug, Subcommand)]
enum PatchCommand {
    /// List the patches, and exit 1 if one no longer changes anything and can be deleted.
    Check,
}

pub(crate) fn status(args: SpecArgs, loaded: &LoadedSpec, out: &mut dyn Write) -> i32 {
    let SpecCommand::Status { json } = args.command;
    let pin: Value = serde_json::from_str(rbx_web::PIN).unwrap_or_default();
    let field = |name: &str| pin.get(name).and_then(Value::as_str).unwrap_or("unknown");
    let builtin = loaded
        .overlays
        .iter()
        .filter(|patch| patch.origin == rbx_web::overlay::Origin::Builtin)
        .count();
    let project = loaded.overlays.len() - builtin;
    // The document as Roblox wrote it: patches must not change these counts.
    let document = Spec::embedded().ok();
    let operations = document.as_ref().map_or(0, Spec::len);
    let raw = document.as_ref().map_or(0, Spec::raw_operation_count);
    let commit = field("commit");
    let date = field("committed_at").split('T').next().unwrap_or_default();
    if json {
        let value = json!({
            "commit": commit,
            "date": date,
            "sha256": field("sha256"),
            "operations": operations,
            "rawOperations": raw,
            "patches": { "builtin": builtin, "project": project },
        });
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        let _ = writeln!(out, "{text}");
    } else {
        let short: String = commit.chars().take(12).collect();
        let _ = writeln!(out, "Roblox OpenAPI document (Roblox/creator-docs)");
        let _ = writeln!(out, "  commit:      {short} ({date})");
        let _ = writeln!(
            out,
            "  operations:  {operations} ({raw} before merging duplicates)"
        );
        let _ = writeln!(out, "  patches:     {builtin} built-in, {project} project");
    }
    0
}

pub(crate) fn patch(args: PatchArgs, loaded: &LoadedSpec, out: &mut dyn Write) -> i32 {
    let PatchCommand::Check = args.command;
    let mut stale = false;
    for (patch, applied) in loaded.overlays.iter().zip(&loaded.applied) {
        let status = if applied.is_stale() {
            "stale"
        } else {
            "active"
        };
        stale |= applied.is_stale();
        let _ = writeln!(
            out,
            "{} ({}): {status} - {}",
            patch.name, patch.origin, patch.reason
        );
    }
    i32::from(stale)
}
