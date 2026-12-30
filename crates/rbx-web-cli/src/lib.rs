//! The `rbx-web` command line.
//!
//! All logic lives here so it can be tested against test doubles: output goes to the writers given to
//! [`run`], variables come from a lookup function, and the transport and clock are generic.
//!
//! [`api`] is public so that another program can offer the same commands over its own patches and
//! credentials, as rollout does.

pub mod api;
mod auth;
pub mod nouns;
mod spec;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use rbx_web::client::{Client, Credentials};
use rbx_web::http::{Clock, RetryPolicy, Sender, Transport};
use rbx_web::overlay::{Dialect, load_spec};

const API_KEY: &str = "ROBLOX_API_KEY";
const UNIVERSE: &str = "ROBLOX_UNIVERSE_ID";
const PLACE: &str = "ROBLOX_PLACE_ID";
/// rollout's name for the key, read when ours is not set, so that a rollout project's `.env` works.
const ROLLOUT_API_KEY: &str = "ROLLOUT_API_KEY";

/// Where a project keeps patches of its own, unless `--patches` says otherwise. Not `patches`:
/// that folder is rollout's, whose files have another header.
const PATCHES: &str = ".rbx-web/patches";

/// The exit code for a command used wrongly: an unknown flag, a missing value, a bad argument.
pub const EXIT_USAGE: i32 = 64;

#[derive(Debug, Parser)]
#[command(
    name = "rbx-web",
    about = "Roblox's web APIs from the command line.",
    disable_version_flag = true,
    arg_required_else_help = true
)]
struct Cli {
    /// Print the version and the Roblox API document it carries.
    #[arg(short = 'V', long)]
    version: bool,
    /// A folder of patch files that correct the document. Default: .rbx-web/patches.
    #[arg(long, global = true, value_name = "DIR")]
    patches: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Find, describe and call any operation Roblox documents.
    Api(Box<api::ApiArgs>),
    /// See which credentials are set and whether they work.
    Auth(auth::AuthArgs),
    /// Show which Roblox API document this build carries.
    Spec(spec::SpecArgs),
    /// Check the patches that correct the document.
    Patch(spec::PatchArgs),
}

/// The text printed by `--version`.
pub fn version_text() -> String {
    let commit = serde_json::from_str::<serde_json::Value>(rbx_web::PIN)
        .ok()
        .and_then(|pin| pin.get("commit")?.as_str().map(str::to_owned))
        .map_or_else(
            || "unknown".to_owned(),
            |commit| commit.chars().take(10).collect(),
        );
    format!(
        "rbx-web {}\nspec: Roblox/creator-docs {commit} (CC-BY-4.0, \u{a9} Roblox Corporation)\n",
        env!("CARGO_PKG_VERSION"),
    )
}

/// A Roblox ID, kept as text: it is only ever put in a URL.
pub(crate) fn digits(text: &str) -> Result<String, String> {
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(text.to_owned())
    } else {
        Err("must be a string of digits".to_owned())
    }
}

fn credentials(env: &dyn Fn(&str) -> Option<String>) -> Credentials {
    Credentials::from_lookup(|name| {
        let value = env(name);
        if name == API_KEY && value.as_deref().is_none_or(|value| value.trim().is_empty()) {
            return env(ROLLOUT_API_KEY);
        }
        value
    })
}

/// Runs the command line and returns the exit code: 0 for success, 1 when the command ran and
/// failed, 64 when it was used wrongly.
///
/// `env` gives the value of the variable called exactly the name it is asked:
/// [`rbx_web::env::DotEnv::variable`] is that for the process's environment and then `.env`.
pub async fn run<T: Transport, C: Clock>(
    args: impl IntoIterator<Item = String>,
    env: &dyn Fn(&str) -> Option<String>,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let nouns = match nouns::builtin() {
        Ok(nouns) => nouns,
        Err(error) => {
            let _ = writeln!(err, "error: {error}");
            return 1;
        }
    };
    let command = Cli::command().subcommands(nouns.iter().map(nouns::command));
    let matches = match command.try_get_matches_from(args) {
        Ok(matches) => matches,
        Err(error) => {
            let text = error.render().to_string();
            // Help and the version go to standard output and exit 0; every real error is usage.
            if error.use_stderr() {
                let _ = write!(err, "{text}");
                return EXIT_USAGE;
            }
            let _ = write!(out, "{text}");
            return error.exit_code();
        }
    };
    if matches.get_flag("version") {
        let _ = write!(out, "{}", version_text());
        return 0;
    }

    let given = matches.get_one::<PathBuf>("patches");
    if let Some(directory) = given
        && !directory.is_dir()
    {
        let _ = writeln!(
            err,
            "error: --patches: {} is not a folder",
            directory.display()
        );
        return 1;
    }
    let directory = given.cloned().unwrap_or_else(|| PathBuf::from(PATCHES));
    let loaded = match load_spec(Some(&directory), &Dialect::RBX_WEB) {
        Ok(loaded) => loaded,
        Err(error) => {
            let _ = writeln!(err, "error: {error}");
            return 1;
        }
    };

    if let Some((name, matches)) = matches.subcommand()
        && let Some(noun) = nouns.iter().find(|noun| noun.name == name)
    {
        let Some((verb, matches)) = matches.subcommand().and_then(|(name, matches)| {
            let verb = noun.verbs.iter().find(|verb| verb.name == name)?;
            Some((verb, matches))
        }) else {
            return EXIT_USAGE;
        };
        let sender = Sender::new(transport, clock, RetryPolicy::default());
        let client = Client::new(Arc::new(loaded.spec), sender, credentials(env));
        return Box::pin(nouns::run(verb, matches, env, client, out, err)).await;
    }

    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(error) => {
            let _ = write!(err, "{}", error.render());
            return EXIT_USAGE;
        }
    };
    match cli.command {
        Some(Command::Api(args)) => {
            Box::pin(api::run(
                *args,
                loaded,
                &Dialect::RBX_WEB,
                credentials(env),
                transport,
                clock,
                out,
                err,
            ))
            .await
        }
        Some(Command::Auth(args)) => {
            Box::pin(auth::run(
                args,
                loaded.spec,
                env,
                credentials(env),
                transport,
                clock,
                out,
                err,
            ))
            .await
        }
        Some(Command::Spec(args)) => spec::status(args, &loaded, out),
        Some(Command::Patch(args)) => spec::patch(args, &loaded, out),
        None => {
            let _ = write!(err, "{}", Cli::command().render_help());
            EXIT_USAGE
        }
    }
}

#[cfg(test)]
mod tests;
