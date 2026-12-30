//! Makes the call a command describes and prints the answer.

use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;

use clap::ArgMatches;
use rbx_web::client::{
    CallBody, CallOptions, CallOutcome, Client, ClientError, CookiePolicy, content_type_for,
};
use rbx_web::http::{Clock, Transport};
use rbx_web::lenient::Warnings;
use serde_json::{Map, Value};

use super::{BodyKind, Input, InputType, Source, Target, Verb, Wait};
use crate::api::{form_file, print_plan, print_warnings, report_error};
use crate::{PLACE, UNIVERSE, digits};

/// How often, and for how long in all, a long-running operation is asked whether it is done.
const WAIT_STEP: Duration = Duration::from_secs(1);
const WAIT_LONGEST: Duration = Duration::from_secs(120);

/// Runs a command and returns the exit code: 0, or 1 when it failed.
pub(crate) async fn run<T: Transport, C: Clock>(
    verb: &Verb,
    matches: &ArgMatches,
    env: &dyn Fn(&str) -> Option<String>,
    client: Client<T, C>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let client = if matches.get_flag("key-only") {
        client.with_cookie_policy(CookiePolicy::KeyOnly)
    } else {
        client
    };
    let (params, body) = match request(verb, matches, env) {
        Ok(request) => request,
        Err(message) => {
            let _ = writeln!(err, "error: {message}");
            return 1;
        }
    };
    let options = CallOptions::default();
    if matches.get_flag("dry-run") {
        return match client.plan(&verb.op, &params, body, &options) {
            Ok(plan) => {
                print_plan(&plan, out);
                print_warnings(&plan.warnings, err);
                0
            }
            Err(error) => report_error(client.spec(), &error, err),
        };
    }
    if let Some(why) = &verb.confirm
        && !matches.get_flag("yes")
    {
        let _ = writeln!(err, "error: {why}; pass --yes to do it");
        return 1;
    }
    let result = match &verb.items {
        Some(items) => list(verb, items, matches, &client, &params, &options, out, err).await,
        None => one(verb, matches, &client, &params, body, &options, out, err).await,
    };
    result.unwrap_or_else(|error| report_error(client.spec(), &error, err))
}

#[allow(clippy::too_many_arguments)]
async fn list<T: Transport, C: Clock>(
    verb: &Verb,
    items: &str,
    matches: &ArgMatches,
    client: &Client<T, C>,
    params: &Map<String, Value>,
    options: &CallOptions,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, ClientError> {
    let limit = matches.get_one::<u32>("limit").copied().unwrap_or(u32::MAX);
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut read = 0;
    let pages = client
        .call_pages(&verb.op, params, options, |page| {
            let rows = page.json.as_ref().and_then(|json| json.pointer(items));
            read += rows.and_then(Value::as_array).map_or(0, Vec::len);
            read >= limit
        })
        .await?;
    let mut merged = pages.merged().unwrap_or(Value::Null);
    let Some(rows) = merged.pointer_mut(items).and_then(Value::as_array_mut) else {
        // An answer in another shape is shown as it is: it may still say what is wanted.
        let _ = writeln!(
            err,
            "warning: {}: expected a list at `{items}`; this is the whole answer",
            verb.op
        );
        print_json(&merged, out);
        return Ok(0);
    };
    let cut = rows.len() > limit;
    rows.truncate(limit);
    let shown = rows.len();
    if matches.get_flag("json") {
        print_json(&merged, out);
    } else {
        print_table(&verb.show, rows, out);
    }
    if cut || pages.end == rbx_web::client::PagesEnd::Enough {
        let _ = writeln!(err, "showing the first {shown}; pass --limit to see more");
    } else if !pages.is_complete() {
        let _ = writeln!(err, "warning: {}", crate::api::incomplete(pages.end));
    }
    let mut warnings = Warnings::new();
    for page in pages.outcomes {
        warnings.extend(page.warnings);
    }
    print_warnings(&warnings, err);
    Ok(0)
}

#[allow(clippy::too_many_arguments)]
async fn one<T: Transport, C: Clock>(
    verb: &Verb,
    matches: &ArgMatches,
    client: &Client<T, C>,
    params: &Map<String, Value>,
    body: CallBody,
    options: &CallOptions,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, ClientError> {
    let mut outcome = client.call(&verb.op, params, body, options).await?;
    if let Some(wait) = &verb.wait {
        match finish(wait, client, outcome, options, err).await? {
            Ok(finished) => outcome = finished,
            Err(message) => {
                let _ = writeln!(err, "error: {message}");
                return Ok(1);
            }
        }
    }
    match &outcome.json {
        Some(json) if verb.show.is_empty() || matches.get_flag("json") => print_json(json, out),
        Some(json) => print_members(&verb.show, json, out),
        None if outcome.body.is_empty() => {
            let _ = writeln!(err, "done");
        }
        None => {
            let _ = out.write_all(&outcome.body);
        }
    }
    print_warnings(&outcome.warnings, err);
    Ok(0)
}

/// Asks whether a long-running operation is done until it is, and returns the answer that says so.
/// `Ok(Err(_))` when the operation failed, or was not done in time.
async fn finish<T: Transport, C: Clock>(
    wait: &Wait,
    client: &Client<T, C>,
    first: CallOutcome,
    options: &CallOptions,
    err: &mut dyn Write,
) -> Result<Result<CallOutcome, String>, ClientError> {
    let at = |outcome: &CallOutcome, pointer: &str| {
        outcome
            .json
            .as_ref()
            .and_then(|json| json.pointer(pointer))
            .filter(|value| !value.is_null())
            .cloned()
    };
    let Some(id) = at(&first, &wait.from) else {
        return Ok(Err(format!(
            "Roblox took the call and named no operation at `{}`; nothing says whether it finished",
            wait.from
        )));
    };
    let id = scalar(&id);
    let mut params = Map::new();
    params.insert(wait.param.clone(), Value::String(id.clone()));
    let mut waited = Duration::ZERO;
    let mut outcome = first;
    loop {
        if let Some(message) = at(&outcome, &wait.failed) {
            return Ok(Err(format!("Roblox refused it: {}", scalar(&message))));
        }
        if at(&outcome, &wait.done) == Some(Value::Bool(true)) {
            return Ok(Ok(outcome));
        }
        if waited >= WAIT_LONGEST {
            return Ok(Err(format!(
                "operation {id} is not done after {} seconds, and may still finish; ask again with: rbx-web api call '{}' -p {}={id}",
                WAIT_LONGEST.as_secs(),
                wait.op,
                wait.param
            )));
        }
        if waited.is_zero() {
            let _ = writeln!(err, "waiting for operation {id}");
        }
        client.sleep(WAIT_STEP).await;
        waited += WAIT_STEP;
        outcome = client
            .call(&wait.op, &params, CallBody::None, options)
            .await?;
    }
}

// ------------------------------------------------------------- request

type Request = (Map<String, Value>, CallBody);

/// The parameters and the body the arguments make.
fn request(
    verb: &Verb,
    matches: &ArgMatches,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Request, String> {
    let mut params = Map::new();
    for (name, source) in &verb.params {
        let value = match source {
            Source::Literal(value) => value.clone(),
            Source::Argument(argument) => text(matches, argument).unwrap_or_default().into(),
            Source::Universe => id(matches, env, "universe", UNIVERSE)?.into(),
            Source::Place => id(matches, env, "place", PLACE)?.into(),
        };
        params.insert(name.clone(), value);
    }

    let mut body = Map::new();
    let mut texts: Vec<(String, String)> = Vec::new();
    let mut json_fields: Vec<(String, Value)> = Vec::new();
    let mut files = Vec::new();
    let mut place = |target: &Target, value: Value| match target {
        Target::Parameter(name) => {
            params.insert(name.clone(), value);
        }
        Target::Body(pointer) => put(&mut body, pointer, value),
        Target::Field(name) => texts.push((name.clone(), scalar(&value))),
        Target::FieldJson(name, pointer) => {
            if !json_fields.iter().any(|(field, _)| field == name) {
                json_fields.push((name.clone(), Value::Object(Map::new())));
            }
            for (field, object) in &mut json_fields {
                if field == name
                    && let Value::Object(object) = object
                {
                    put(object, pointer, value.clone());
                }
            }
        }
    };
    for (target, value) in &verb.fixed {
        place(target, value.clone());
    }
    let mut given = 0;
    for input in verb.arguments.iter().chain(&verb.options) {
        if input.kind == InputType::File {
            let Some(path) = matches.get_one::<PathBuf>(&input.name) else {
                continue;
            };
            let Target::Field(field) = &input.to else {
                return Err(format!("`{}` is a file and goes in a form", input.name));
            };
            files.push(form_file(field, path)?);
        } else if let Some(value) = value(matches, input) {
            place(&input.to, value);
        } else {
            continue;
        }
        given += 1;
    }
    // A command with no flags to give always sends the same body, which may be `{}`.
    if given == 0
        && !verb.options.is_empty()
        && matches!(verb.body, BodyKind::Json | BodyKind::Form)
    {
        let flags: Vec<String> = verb
            .options
            .iter()
            .map(|option| format!("--{}", option.name))
            .collect();
        return Err(format!(
            "nothing to change; give one of {}",
            flags.join(", ")
        ));
    }
    if let Some(mask) = &verb.mask {
        let members: Vec<&str> = body.keys().map(String::as_str).collect();
        params.insert(mask.clone(), members.join(",").into());
    }
    let body = match verb.body {
        BodyKind::None => CallBody::None,
        BodyKind::Json => CallBody::Json(Value::Object(body)),
        BodyKind::Form => {
            texts.extend(
                json_fields
                    .into_iter()
                    .map(|(name, value)| (name, value.to_string())),
            );
            CallBody::Multipart {
                fields: texts,
                files,
            }
        }
        BodyKind::File => {
            let path = matches
                .get_one::<PathBuf>("file")
                .ok_or("no file was given")?;
            let data = std::fs::read(path)
                .map_err(|error| format!("cannot read file {}: {error}", path.display()))?;
            CallBody::Bytes {
                content_type: content_type_for(&path.to_string_lossy()).to_owned(),
                data,
            }
        }
    };
    Ok((params, body))
}

fn text(matches: &ArgMatches, name: &str) -> Option<String> {
    matches.get_one::<String>(name).cloned()
}

fn value(matches: &ArgMatches, input: &Input) -> Option<Value> {
    let name = &input.name;
    match input.kind {
        InputType::Text => text(matches, name).map(Value::String),
        InputType::Integer => matches.get_one::<i64>(name).copied().map(Value::from),
        InputType::Boolean => matches.get_one::<bool>(name).copied().map(Value::Bool),
        InputType::Json => matches.get_one::<Value>(name).cloned(),
        InputType::File => None,
    }
}

/// `--universe`, or the variable that stands for it.
fn id(
    matches: &ArgMatches,
    env: &dyn Fn(&str) -> Option<String>,
    flag: &str,
    variable: &str,
) -> Result<String, String> {
    if let Some(given) = text(matches, flag) {
        return Ok(given);
    }
    match env(variable).map(|value| value.trim().to_owned()) {
        Some(value) if !value.is_empty() => {
            digits(&value).map_err(|error| format!("{variable} {error}"))
        }
        _ => Err(format!("no {flag}; pass --{flag} ID or set {variable}")),
    }
}

/// Puts `value` at `pointer`, making the objects on the way.
fn put(object: &mut Map<String, Value>, pointer: &str, value: Value) {
    let path = pointer.trim_start_matches('/');
    match path.split_once('/') {
        None => {
            object.insert(path.to_owned(), value);
        }
        Some((first, rest)) => {
            let inner = object
                .entry(first.to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Value::Object(inner) = inner {
                put(inner, rest, value);
            }
        }
    }
}

// -------------------------------------------------------------- output

fn print_json(value: &Value, out: &mut dyn Write) {
    let text = serde_json::to_string_pretty(value).unwrap_or_default();
    let _ = writeln!(out, "{text}");
}

fn scalar(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A value on one line: a name with a line break in it must not make two rows.
fn cell(row: &Value, pointer: &str) -> String {
    let text = row.pointer(pointer).map(scalar).unwrap_or_default();
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        "-".to_owned()
    } else {
        line
    }
}

fn print_members(show: &[(String, String)], answer: &Value, out: &mut dyn Write) {
    let width = show.iter().map(|(label, _)| label.len()).max().unwrap_or(0) + 1;
    for (label, pointer) in show {
        let label = format!("{label}:");
        let _ = writeln!(out, "{label:<width$} {}", cell(answer, pointer));
    }
}

fn print_table(show: &[(String, String)], rows: &[Value], out: &mut dyn Write) {
    let mut table: Vec<Vec<String>> = vec![show.iter().map(|(label, _)| label.clone()).collect()];
    for row in rows {
        table.push(show.iter().map(|(_, pointer)| cell(row, pointer)).collect());
    }
    let width = |column: usize| {
        let cells = table.iter().filter_map(|row| row.get(column));
        cells.map(|cell| cell.chars().count()).max().unwrap_or(0)
    };
    let widths: Vec<usize> = (0..show.len()).map(width).collect();
    for row in &table {
        let mut line = String::new();
        for (cell, width) in row.iter().zip(&widths) {
            line.push_str(&format!("{cell:<width$}  "));
        }
        let _ = writeln!(out, "{}", line.trim_end());
    }
}
