//! The `auth` commands: which credentials there are, whether they work, and what a key needs.

use std::io::Write;
use std::sync::Arc;

use clap::{Args, Subcommand};
use rbx_web::client::{Check, Client, Credentials, StatusOnly};
use rbx_web::http::{Clock, RetryPolicy, Sender, Transport};
use rbx_web::spec::Spec;
use serde_json::json;

use crate::{API_KEY, UNIVERSE};

#[derive(Debug, Args)]
pub(crate) struct AuthArgs {
    #[command(subcommand)]
    command: AuthCommand,
}

#[derive(Debug, Subcommand)]
enum AuthCommand {
    /// Say which credentials are set and try each with one harmless read.
    ///
    /// Shows no credential and no account name. Exits 1 when a credential that is set does not work.
    Status(StatusArgs),
    /// List the scopes an API key needs for these operations.
    Scopes(ScopesArgs),
}

#[derive(Debug, Args)]
struct StatusArgs {
    /// The experience to try the API key on. Default: ROBLOX_UNIVERSE_ID.
    #[arg(long, short, value_name = "ID", value_parser = crate::digits)]
    universe: Option<String>,
    /// Send nothing: only say which credentials are set.
    #[arg(long)]
    offline: bool,
    /// Print JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Debug, Args)]
struct ScopesArgs {
    /// Operation IDs, aliases or Roblox `operationId`s.
    #[arg(required = true)]
    operations: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run<T: Transport, C: Clock>(
    args: AuthArgs,
    spec: Spec,
    env: &dyn Fn(&str) -> Option<String>,
    credentials: Credentials,
    transport: T,
    clock: C,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let has_key = credentials.api_key.is_some();
    let has_cookie = credentials.cookie.is_some();
    let policy = RetryPolicy {
        max_attempts: 1,
        ..RetryPolicy::default()
    };
    let sender = Sender::new(StatusOnly(transport), clock, policy);
    let client = Client::new(Arc::new(spec), sender, credentials);
    let args = match args.command {
        AuthCommand::Scopes(args) => return scopes(&client, &args.operations, out, err),
        AuthCommand::Status(args) => args,
    };

    let universe = args.universe.or_else(|| {
        env(UNIVERSE)
            .map(|value| value.trim().to_owned())
            .filter(|value| crate::digits(value).is_ok())
    });
    let not_tried = |why: &str| Check::NotRun(format!("set, not tried ({why})"));
    let api_key = match universe {
        _ if !has_key => Check::NotRun(format!("{API_KEY} is not set")),
        _ if args.offline => not_tried("--offline"),
        Some(universe) => client.check_api_key(&universe).await,
        None => not_tried("pass --universe ID to try it on an experience"),
    };
    let cookie = if args.offline && has_cookie {
        not_tried("--offline")
    } else {
        client.check_cookie().await
    };

    if args.json {
        let value = json!({ "apiKey": api_key.to_json(), "cookie": cookie.to_json() });
        let text = serde_json::to_string_pretty(&value).unwrap_or_default();
        let _ = writeln!(out, "{text}");
    } else {
        for (name, check) in [("API key", &api_key), ("cookie", &cookie)] {
            let (status, message) = match check {
                Check::Ok(message) => ("ok", message),
                Check::Failed(message) => ("failed", message),
                Check::NotRun(message) => ("-", message),
            };
            let _ = writeln!(out, "{name:<8} {status:<7} {message}");
        }
    }
    let failed = |check: &Check| matches!(check, Check::Failed(_));
    i32::from(failed(&api_key) || failed(&cookie))
}

fn scopes<T: Transport, C: Clock>(
    client: &Client<T, C>,
    operations: &[String],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let names: Vec<&str> = operations.iter().map(String::as_str).collect();
    let mut code = 0;
    for name in &names {
        match client.spec().operation(name) {
            None => {
                code = crate::api::unknown_operation(client.spec(), name, err);
            }
            Some(operation) if !operation.transports.iter().any(|t| t.auth.api_key) => {
                let _ = writeln!(err, "note: {} takes no API key", operation.id);
            }
            Some(_) => {}
        }
    }
    if code == 0 {
        for scope in client.required_scopes(&names) {
            let _ = writeln!(out, "{scope}");
        }
    }
    code
}
