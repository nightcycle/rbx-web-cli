//! The command files as clap commands.

use clap::{Arg, ArgAction, ArgGroup, Command, value_parser};

use crate::{PLACE, UNIVERSE, digits};

use super::{BodyKind, Input, InputType, Noun, Source, Verb};

/// The most rows a list prints when `--limit` is not given.
const DEFAULT_LIMIT: &str = "100";

/// The clap command of a noun.
pub(crate) fn command(noun: &Noun) -> Command {
    Command::new(noun.name.clone())
        .about(short(&noun.about))
        .subcommand_required(true)
        .arg_required_else_help(true)
        .subcommands(noun.verbs.iter().map(verb_command))
}

fn verb_command(verb: &Verb) -> Command {
    let mut command = Command::new(verb.name.clone())
        .about(short(&verb.about))
        .after_help(format!("Calls {}", verb.op));
    for (_, source) in &verb.params {
        command = match source {
            Source::Argument(name) => command.arg(
                Arg::new(name.clone())
                    .required(true)
                    .value_name(name.to_uppercase()),
            ),
            Source::Universe => command.arg(id_flag("universe", "experience", UNIVERSE, 'u')),
            Source::Place => command.arg(id_flag("place", "place", PLACE, 'p')),
            Source::Literal(_) => command,
        };
    }
    for input in &verb.arguments {
        command = command.arg(typed(
            Arg::new(input.name.clone())
                .required(true)
                .value_name(input.name.to_uppercase())
                .help(short(&input.about)),
            input,
        ));
    }
    if verb.body == BodyKind::File {
        command = command.arg(
            Arg::new("file")
                .required(true)
                .value_name("FILE")
                .value_parser(value_parser!(std::path::PathBuf))
                .help("The file to send"),
        );
    }
    for input in &verb.options {
        command = command.arg(typed(
            Arg::new(input.name.clone())
                .long(input.name.clone())
                .value_name("TEXT")
                .required(input.required)
                .help(short(&input.about)),
            input,
        ));
    }
    if !verb.one_of.is_empty() {
        command = command.group(
            ArgGroup::new("one of")
                .args(verb.one_of.clone())
                .required(true),
        );
    }
    if verb.items.is_some() {
        command = command.arg(
            Arg::new("limit")
                .long("limit")
                .short('L')
                .value_name("ROWS")
                .default_value(DEFAULT_LIMIT)
                .value_parser(value_parser!(u32).range(1..))
                .help("The most rows to read"),
        );
    }
    if let Some(why) = &verb.confirm {
        command = command.arg(flag("yes", &format!("Do it: {why}")));
    }
    command
        .arg(flag("json", "Print Roblox's whole answer as JSON"))
        .arg(flag("key-only", "Refuse to use the cookie"))
        .arg(flag(
            "dry-run",
            "Print what would be sent, and send nothing",
        ))
}

/// A sentence as clap shows its own: with no full stop at the end.
fn short(about: &str) -> String {
    about.strip_suffix('.').unwrap_or(about).to_owned()
}

fn flag(name: &str, help: &str) -> Arg {
    Arg::new(name.to_owned())
        .long(name.to_owned())
        .action(ArgAction::SetTrue)
        .help(help.to_owned())
}

fn id_flag(name: &str, what: &str, variable: &str, short: char) -> Arg {
    Arg::new(name.to_owned())
        .long(name.to_owned())
        .short(short)
        .value_name("ID")
        .value_parser(digits)
        .help(format!("The {what}'s ID. Default: {variable}"))
}

fn typed(arg: Arg, input: &Input) -> Arg {
    let arg = match &input.default {
        Some(default) => arg.default_value(default.clone()),
        None => arg,
    };
    match input.kind {
        InputType::Text => arg,
        InputType::Integer => arg.value_parser(value_parser!(i64)).value_name("NUMBER"),
        InputType::Boolean => arg
            .value_parser(value_parser!(bool))
            .value_name("true|false"),
        InputType::Json => arg.value_parser(json_value),
        InputType::File => arg
            .value_parser(value_parser!(std::path::PathBuf))
            .value_name("PATH"),
    }
}

fn json_value(text: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(text).map_err(|error| format!("not valid JSON: {error}"))
}
