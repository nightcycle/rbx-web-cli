//! Holds what this repository says about Roblox's document to a copy of the document.

use std::collections::BTreeSet;

use rbx_web::coverage::Coverage;
use rbx_web::overlay::{Overlay, apply_to_spec};
use rbx_web::spec::Spec;
use rbx_web_cli::nouns;
use serde_json::{Value, json};

use crate::{TaskOutput, validation};

/// Something said of the document that is not so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Problem {
    /// `patch`, `command` or `coverage`.
    pub(crate) kind: &'static str,
    /// The patch or the command; for coverage, the record.
    pub(crate) name: String,
    pub(crate) message: String,
}

#[derive(Debug)]
pub(crate) struct Contract {
    pub(crate) problems: Vec<Problem>,
    /// Patches that no longer change the document, and can be deleted.
    pub(crate) stale_overlays: Vec<String>,
}

impl Contract {
    pub(crate) fn problems_json(&self) -> Value {
        self.problems
            .iter()
            .map(|problem| {
                json!({
                    "kind": problem.kind,
                    "name": problem.name,
                    "message": problem.message,
                })
            })
            .collect()
    }
}

/// Checks the patches, the commands and the record of checked operations against `spec`, which is
/// the document as Roblox wrote it. A patch that fails is left out, and the rest is still checked.
pub(crate) fn check(spec: &Spec, overlays: &[Overlay]) -> Result<Contract, String> {
    let mut spec = spec.clone();
    let mut problems = Vec::new();
    let mut stale_overlays = Vec::new();
    for overlay in overlays {
        match apply_to_spec(&mut spec, std::slice::from_ref(overlay)) {
            Ok(applied) => stale_overlays.extend(
                applied
                    .into_iter()
                    .filter(rbx_web::overlay::Applied::is_stale)
                    .map(|applied| applied.name),
            ),
            Err(error) => problems.push(Problem {
                kind: "patch",
                name: overlay.name.clone(),
                message: error.to_string(),
            }),
        }
    }
    problems.extend(
        nouns::problems(&nouns::builtin()?, &spec)
            .into_iter()
            .map(|problem| Problem {
                kind: "command",
                name: problem.command,
                message: problem.message,
            }),
    );
    let coverage = Coverage::embedded().map_err(|error| error.to_string())?;
    problems.extend(coverage.problems(&spec).into_iter().map(|message| Problem {
        kind: "coverage",
        name: "checked.yml".to_owned(),
        message,
    }));
    Ok(Contract {
        problems,
        stale_overlays,
    })
}

/// The IDs, as these documents spell them, of the operations a command calls or the record lists.
pub(crate) fn used_operations(specs: &[&Spec]) -> Result<BTreeSet<String>, String> {
    let coverage = Coverage::embedded().map_err(|error| error.to_string())?;
    let nouns = nouns::builtin()?;
    let called: Vec<&str> = nouns
        .iter()
        .flat_map(|noun| &noun.verbs)
        .flat_map(nouns::Verb::operations)
        .collect();
    let mut used = BTreeSet::new();
    for spec in specs {
        used.extend(
            called
                .iter()
                .filter_map(|id| Some(spec.operation(id)?.id.clone())),
        );
        used.extend(
            spec.operations()
                .filter(|operation| coverage.evidence(operation).is_some())
                .map(|operation| operation.id.clone()),
        );
    }
    Ok(used)
}

pub(crate) fn run(args: &[String]) -> Result<TaskOutput, String> {
    let options = validation::options(args, &["--format"])?;
    let json = match options.get("--format").copied() {
        None | Some("text") => false,
        Some("json") => true,
        Some(_) => return Err(validation::usage("contract --format is text or json.")),
    };
    let spec = Spec::embedded().map_err(|error| error.to_string())?;
    let overlays = rbx_web::overlay::builtin().map_err(|error| error.to_string())?;
    let contract = check(&spec, &overlays)?;
    let text = if json {
        let value = json!({
            "problems": contract.problems_json(),
            "stale_patches": contract.stale_overlays,
        });
        serde_json::to_string_pretty(&value).map_err(|error| error.to_string())?
    } else {
        let mut lines: Vec<String> = contract
            .problems
            .iter()
            .map(|problem| format!("{} {}: {}", problem.kind, problem.name, problem.message))
            .collect();
        lines.extend(
            contract
                .stale_overlays
                .iter()
                .map(|name| format!("patch {name}: changes nothing; it can be deleted")),
        );
        if lines.is_empty() {
            lines
                .push("the commands, patches and record agree with the pinned document".to_owned());
        }
        lines.join("\n")
    };
    let clean = contract.problems.is_empty() && contract.stale_overlays.is_empty();
    Ok(TaskOutput {
        text,
        exit_code: u8::from(!clean),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    pub(crate) const EXPERIENCE: &str = "GET apis/cloud/v2/universes/{universeId}";
    pub(crate) const EXPERIENCE_UPDATE: &str = "PATCH apis/cloud/v2/universes/{universeId}";
    pub(crate) const PLACE_LIST: &str = "GET develop/v1/universes/{universeId}/places";

    pub(crate) fn pinned() -> Spec {
        static SPEC: std::sync::OnceLock<Spec> = std::sync::OnceLock::new();
        SPEC.get_or_init(|| Spec::embedded().unwrap()).clone()
    }

    pub(crate) fn without_experience_name() -> Spec {
        let mut spec = pinned();
        spec.apply_patch(
            &json!({"components": {"schemas": {"OpenCloudUniversesService.Universe": {"properties": {"displayName": null}}}}}),
        )
        .unwrap();
        spec
    }

    pub(crate) fn remove_operation(spec: &Spec, id: &str) -> Spec {
        let mut document = spec.document().clone();
        for transport in &spec.operation(id).unwrap().transports {
            let (parent, method) = transport.pointer.rsplit_once('/').unwrap();
            document
                .pointer_mut(parent)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(method);
        }
        Spec::from_value(document).unwrap()
    }

    #[test]
    fn the_pinned_document_passes() {
        for format in [&[][..], &["--format".to_owned(), "json".to_owned()]] {
            let output = run(format).unwrap();
            assert_eq!(output.exit_code, 0, "{}", output.text);
        }
        assert!(run(&["--format".to_owned(), "xml".to_owned()]).is_err());
    }

    #[test]
    fn an_operation_that_is_gone_is_a_problem_for_all_that_name_it() {
        let gone = "GET badges/v1/badges/{badgeId}";
        let spec = remove_operation(&pinned(), gone);
        let contract = check(&spec, &rbx_web::overlay::builtin().unwrap()).unwrap();
        let found: Vec<(&str, &str)> = contract
            .problems
            .iter()
            .map(|problem| (problem.kind, problem.name.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("patch", "public-reads"),
                ("command", "badge view"),
                ("coverage", "checked.yml"),
            ]
        );
    }

    #[test]
    fn commands_and_the_record_use_their_operations() {
        let used = used_operations(&[&pinned()]).unwrap();
        // A command calls it, a command waits on it, and only the record has it.
        for id in [
            PLACE_LIST,
            "GET apis/assets/v1/operations/{operationId}",
            "GET develop/v2/places/{placeId}",
        ] {
            assert!(used.contains(id), "{id}");
        }
    }
}
