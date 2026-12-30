//! Holds the command files to the spec, so that a change Roblox makes shows up as a failed check and
//! not as a command that fails for a user.

use rbx_web::spec::{Operation, ParamLocation, Spec, request_fields, response_fields};

use super::{BodyKind, Noun, Source, Target, Verb};

/// One thing a command says that the spec does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The command, as it is typed: `badge list`.
    pub command: String,
    pub message: String,
}

/// What is wrong with these commands against this spec. Empty when nothing is.
pub fn problems(nouns: &[Noun], spec: &Spec) -> Vec<Problem> {
    let mut found = Vec::new();
    for noun in nouns {
        for verb in &noun.verbs {
            check(verb, spec, &mut |message| {
                found.push(Problem {
                    command: format!("{} {}", noun.name, verb.name),
                    message,
                });
            });
        }
    }
    found
}

fn squash(name: &str) -> String {
    name.replace('_', "").to_lowercase()
}

fn has_parameter(operation: &Operation, name: &str) -> bool {
    let name = squash(name);
    operation
        .transports
        .iter()
        .flat_map(|transport| &transport.parameters)
        .any(|parameter| squash(&parameter.name) == name)
}

fn check(verb: &Verb, spec: &Spec, problem: &mut dyn FnMut(String)) {
    let Some(operation) = spec.operation(&verb.op) else {
        return problem(format!("the spec has no operation `{}`", verb.op));
    };
    let Some(transport) = operation.transports.first() else {
        return problem(format!("`{}` has no transport", verb.op));
    };
    let targets = || {
        let inputs = verb.arguments.iter().chain(&verb.options);
        inputs
            .map(|input| &input.to)
            .chain(verb.fixed.iter().map(|(target, _)| target))
    };

    let mut given: Vec<&str> = verb.params.iter().map(|(name, _)| name.as_str()).collect();
    given.extend(targets().filter_map(|target| match target {
        Target::Parameter(name) => Some(name.as_str()),
        _ => None,
    }));
    given.extend(verb.mask.as_deref());
    for name in &given {
        if !has_parameter(operation, name) {
            problem(format!("the operation takes no parameter `{name}`"));
        }
    }
    for parameter in &transport.parameters {
        if (parameter.required || parameter.location == ParamLocation::Path)
            && !given
                .iter()
                .any(|name| squash(name) == squash(&parameter.name))
        {
            problem(format!("nothing fills the parameter `{}`", parameter.name));
        }
    }

    let offers = |kind: &str| {
        transport
            .request_content_types
            .iter()
            .any(|offered| offered == kind)
    };
    match verb.body {
        BodyKind::Json if !offers("application/json") => {
            problem("the operation takes no JSON body".to_owned());
        }
        BodyKind::Form if !offers("multipart/form-data") => {
            problem("the operation takes no form".to_owned());
        }
        BodyKind::File if transport.request_content_types.is_empty() => {
            problem("the operation takes no body".to_owned());
        }
        _ => {}
    }
    let sent = request_fields(spec, transport);
    for target in targets() {
        let (fits, field) = match target {
            Target::Parameter(_) => continue,
            Target::Body(pointer) => (verb.body == BodyKind::Json, pointer.clone()),
            Target::Field(name) => (verb.body == BodyKind::Form, format!("/{name}")),
            // What a field of JSON text holds is not in the document.
            Target::FieldJson(name, _) => (verb.body == BodyKind::Form, format!("/{name}")),
        };
        if !fits {
            problem(format!("`{field}` does not go with this kind of body"));
        } else if !sent.contains_key(&field) {
            problem(format!("the request has no field `{field}`"));
        }
    }

    // The answer shown is that of the call that says a long-running operation is done.
    let answering = match &verb.wait {
        None => Some(transport),
        Some(wait) => {
            let waited = spec.operation(&wait.op);
            if !waited.is_some_and(|operation| has_parameter(operation, &wait.param)) {
                problem(format!("`{}` cannot be waited on", wait.op));
            }
            waited.and_then(|operation| operation.transports.first())
        }
    };
    let Some(answering) = answering else { return };
    let answer = response_fields(spec, answering);
    let rows = verb.items.as_deref().map(|items| {
        if !answer.contains_key(items) {
            problem(format!("the answer has no list `{items}`"));
        }
        format!("{items}/[]")
    });
    for (label, pointer) in &verb.show {
        let field = format!("{}{pointer}", rows.as_deref().unwrap_or(""));
        // What an operation made is any object at all in the document.
        if verb.wait.is_some() && field.starts_with("/response/") {
            continue;
        }
        if !answer.contains_key(&field) {
            problem(format!("the answer has no field `{field}` ({label})"));
        }
    }
    for flag in &verb.one_of {
        if !verb.options.iter().any(|option| option.name == *flag) {
            problem(format!("`one-of` names no option `{flag}`"));
        }
    }
    let mut positional: Vec<&str> = verb
        .params
        .iter()
        .filter_map(|(_, source)| match source {
            Source::Argument(name) => Some(name.as_str()),
            _ => None,
        })
        .chain(verb.arguments.iter().map(|argument| argument.name.as_str()))
        .chain(verb.options.iter().map(|option| option.name.as_str()))
        .collect();
    positional.sort_unstable();
    if let Some(pair) = positional.windows(2).find(|pair| pair[0] == pair[1]) {
        problem(format!("`{}` is named twice", pair[0]));
    }
}
