//! `rbx-web badge list` and its like: commands that are data.
//!
//! Each file in `commands/` is one noun. Its format is in `commands/README.md`. This module reads the
//! files; `check` holds them to the spec, `cli` gives them to clap, and `run` makes their calls.

mod check;
mod cli;
mod run;

pub use check::{Problem, problems};
pub(crate) use cli::command;
pub(crate) use run::run;

use serde_yaml_ng::{Mapping, Value as Yaml};

/// The files, compiled in. One file and one line here is all a new noun needs.
const FILES: &[(&str, &str)] = &[
    ("asset", include_str!("../../commands/asset.yml")),
    ("badge", include_str!("../../commands/badge.yml")),
    ("datastore", include_str!("../../commands/datastore.yml")),
    ("event", include_str!("../../commands/event.yml")),
    ("experience", include_str!("../../commands/experience.yml")),
    ("group", include_str!("../../commands/group.yml")),
    ("message", include_str!("../../commands/message.yml")),
    ("pass", include_str!("../../commands/pass.yml")),
    ("place", include_str!("../../commands/place.yml")),
    ("product", include_str!("../../commands/product.yml")),
    ("secret", include_str!("../../commands/secret.yml")),
    ("user", include_str!("../../commands/user.yml")),
];

/// One noun: `badge`.
#[derive(Debug, Clone, PartialEq)]
pub struct Noun {
    pub name: String,
    pub about: String,
    pub verbs: Vec<Verb>,
}

/// One command of a noun: `badge list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Verb {
    pub name: String,
    pub about: String,
    /// The operation it calls.
    pub op: String,
    params: Vec<(String, Source)>,
    items: Option<String>,
    show: Vec<(String, String)>,
    body: BodyKind,
    arguments: Vec<Input>,
    options: Vec<Input>,
    fixed: Vec<(Target, serde_json::Value)>,
    mask: Option<String>,
    one_of: Vec<String>,
    wait: Option<Wait>,
    confirm: Option<String>,
}

impl Verb {
    /// Every operation the command calls.
    pub fn operations(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.op.as_str()).chain(self.wait.as_ref().map(|wait| wait.op.as_str()))
    }
}

/// What fills a parameter.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    Universe,
    Place,
    Argument(String),
    Literal(serde_json::Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BodyKind {
    None,
    Json,
    Form,
    File,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputType {
    Text,
    Integer,
    Boolean,
    Json,
    File,
}

/// A flag or a positional argument, and where its value goes.
#[derive(Debug, Clone, PartialEq)]
struct Input {
    name: String,
    about: String,
    to: Target,
    kind: InputType,
    required: bool,
    default: Option<String>,
}

/// Where a value goes in a request.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Target {
    /// A pointer into a JSON body.
    Body(String),
    /// A field of a form.
    Field(String),
    /// A pointer into a form field that holds JSON.
    FieldJson(String, String),
    /// A parameter.
    Parameter(String),
}

/// A long-running operation.
#[derive(Debug, Clone, PartialEq)]
struct Wait {
    op: String,
    param: String,
    from: String,
    done: String,
    failed: String,
}

/// Every noun this build carries, by name.
pub fn builtin() -> Result<Vec<Noun>, String> {
    FILES
        .iter()
        .map(|(name, text)| {
            parse(name, text).map_err(|error| format!("commands/{name}.yml: {error}"))
        })
        .collect()
}

fn parse(name: &str, text: &str) -> Result<Noun, String> {
    let root: Yaml = serde_yaml_ng::from_str(text).map_err(|error| error.to_string())?;
    let root = Keys::new("the file", &root, &["about", "commands"])?;
    let verbs = root
        .entries("commands")?
        .into_iter()
        .map(|(name, value)| parse_verb(&name, value))
        .collect::<Result<_, _>>()?;
    Ok(Noun {
        name: name.to_owned(),
        about: root.text("about")?,
        verbs,
    })
}

fn parse_verb(name: &str, value: &Yaml) -> Result<Verb, String> {
    let keys = Keys::new(
        name,
        value,
        &[
            "about",
            "op",
            "params",
            "items",
            "show",
            "body",
            "arguments",
            "options",
            "fixed",
            "mask",
            "one-of",
            "wait",
            "confirm",
        ],
    )?;
    let params = keys
        .entries("params")?
        .into_iter()
        .map(|(name, value)| Ok((name, parse_source(value)?)))
        .collect::<Result<_, String>>()?;
    let show = keys
        .entries("show")?
        .into_iter()
        .map(|(label, value)| match value.as_str() {
            Some(pointer) if pointer.starts_with('/') => Ok((label, pointer.to_owned())),
            _ => Err(format!("{name}: show.{label} must be a pointer")),
        })
        .collect::<Result<_, _>>()?;
    let body = match keys.optional_text("body")?.as_deref() {
        None => BodyKind::None,
        Some("json") => BodyKind::Json,
        Some("form") => BodyKind::Form,
        Some("file") => BodyKind::File,
        Some(other) => return Err(format!("{name}: unknown body `{other}`")),
    };
    let inputs = |key: &str| -> Result<Vec<Input>, String> {
        keys.entries(key)?
            .into_iter()
            .map(|(input, value)| parse_input(name, &input, value))
            .collect()
    };
    let fixed = keys
        .entries("fixed")?
        .into_iter()
        .map(|(to, value)| Ok((parse_target(&to)?, json(value)?)))
        .collect::<Result<_, String>>()?;
    let one_of = match keys.get("one-of") {
        None => Vec::new(),
        Some(list) => list
            .as_sequence()
            .into_iter()
            .flatten()
            .filter_map(|flag| flag.as_str().map(str::to_owned))
            .collect(),
    };
    let wait = keys
        .get("wait")
        .map(|value| {
            let keys = Keys::new("wait", value, &["op", "param", "from", "done", "failed"])?;
            Ok::<_, String>(Wait {
                op: keys.text("op")?,
                param: keys.text("param")?,
                from: keys.text("from")?,
                done: keys.text("done")?,
                failed: keys.text("failed")?,
            })
        })
        .transpose()?;
    Ok(Verb {
        name: name.to_owned(),
        about: keys.text("about")?,
        op: keys.text("op")?,
        params,
        items: keys.optional_text("items")?,
        show,
        body,
        arguments: inputs("arguments")?,
        options: inputs("options")?,
        fixed,
        mask: keys.optional_text("mask")?,
        one_of,
        wait,
        confirm: keys.optional_text("confirm")?,
    })
}

fn parse_source(value: &Yaml) -> Result<Source, String> {
    Ok(match value.as_str() {
        Some("$universe") => Source::Universe,
        Some("$place") => Source::Place,
        Some(text) if text.starts_with('$') => return Err(format!("unknown value `{text}`")),
        Some(text) => match text
            .strip_prefix('<')
            .and_then(|rest| rest.strip_suffix('>'))
        {
            Some(argument) => Source::Argument(argument.to_owned()),
            None => Source::Literal(text.into()),
        },
        None => Source::Literal(json(value)?),
    })
}

fn parse_input(verb: &str, name: &str, value: &Yaml) -> Result<Input, String> {
    let keys = Keys::new(
        &format!("{verb}.{name}"),
        value,
        &["to", "about", "type", "required", "default"],
    )?;
    let kind = match keys.optional_text("type")?.as_deref() {
        None | Some("string") => InputType::Text,
        Some("integer") => InputType::Integer,
        Some("boolean") => InputType::Boolean,
        Some("json") => InputType::Json,
        Some("file") => InputType::File,
        Some(other) => return Err(format!("{verb}.{name}: unknown type `{other}`")),
    };
    Ok(Input {
        name: name.to_owned(),
        about: keys.text("about")?,
        to: parse_target(&keys.text("to")?)?,
        kind,
        required: keys.get("required").and_then(Yaml::as_bool) == Some(true),
        default: keys.optional_text("default")?,
    })
}

fn parse_target(text: &str) -> Result<Target, String> {
    if let Some(name) = text.strip_prefix('?') {
        return Ok(Target::Parameter(name.to_owned()));
    }
    if text.starts_with('/') {
        return Ok(Target::Body(text.to_owned()));
    }
    match text.split_once(':') {
        Some((field, pointer)) if pointer.starts_with('/') => {
            Ok(Target::FieldJson(field.to_owned(), pointer.to_owned()))
        }
        Some(_) => Err(format!("`{text}` is not a place in a request")),
        None => Ok(Target::Field(text.to_owned())),
    }
}

fn json(value: &Yaml) -> Result<serde_json::Value, String> {
    serde_json::to_value(value).map_err(|error| error.to_string())
}

/// A mapping whose keys are all known, so that a misspelled one is an error and not ignored.
struct Keys<'a> {
    place: String,
    map: &'a Mapping,
}

impl<'a> Keys<'a> {
    fn new(place: &str, value: &'a Yaml, known: &[&str]) -> Result<Self, String> {
        let map = value
            .as_mapping()
            .ok_or_else(|| format!("{place}: must be a mapping"))?;
        for key in map.keys() {
            if !key.as_str().is_some_and(|key| known.contains(&key)) {
                return Err(format!("{place}: unknown key {key:?}"));
            }
        }
        Ok(Self {
            place: place.to_owned(),
            map,
        })
    }

    fn get(&self, key: &str) -> Option<&'a Yaml> {
        self.map.get(key)
    }

    fn optional_text(&self, key: &str) -> Result<Option<String>, String> {
        self.get(key)
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("{}: `{key}` must be text", self.place))
            })
            .transpose()
    }

    fn text(&self, key: &str) -> Result<String, String> {
        self.optional_text(key)?
            .ok_or_else(|| format!("{}: `{key}` is missing", self.place))
    }

    fn entries(&self, key: &str) -> Result<Vec<(String, &'a Yaml)>, String> {
        let Some(value) = self.get(key) else {
            return Ok(Vec::new());
        };
        let error = || format!("{}: `{key}` must be a mapping", self.place);
        value
            .as_mapping()
            .ok_or_else(error)?
            .iter()
            .map(|(name, value)| Ok((name.as_str().ok_or_else(error)?.to_owned(), value)))
            .collect()
    }
}

#[cfg(test)]
mod tests;
