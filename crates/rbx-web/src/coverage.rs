//! How far each operation has been proven against the live API.
//!
//! Roblox's document is generated, and wrong in places. An operation's presence in it says only that it
//! is documented. This is the record of the ones somebody ran, kept as data in `coverage/checked.yml`.

use std::collections::BTreeMap;
use std::fmt;

use serde_yaml_ng::Value as Yaml;
use thiserror::Error;

use crate::spec::{Operation, Spec};

const CHECKED: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/coverage/checked.yml"));

/// How far an operation has been proven, the least first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// In Roblox's document, and not known to have been run.
    Documented,
    /// A read that has answered, with its fields read.
    Probed,
    /// A write that was sent, and its effect read back.
    Verified,
}

impl fmt::Display for Level {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Documented => "documented",
            Self::Probed => "probed",
            Self::Verified => "verified",
        })
    }
}

/// The record is not in the form it must have.
#[derive(Debug, Error)]
#[error("coverage record: {0}")]
pub struct CoverageError(String);

/// What has been run, by operation ID as the record writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Coverage {
    entries: BTreeMap<String, (Level, String)>,
}

impl Coverage {
    /// The record this build carries.
    pub fn embedded() -> Result<Self, CoverageError> {
        Self::from_yaml_str(CHECKED)
    }

    /// Reads a record: two mappings, `probed` and `verified`, from an operation ID to the evidence.
    pub fn from_yaml_str(text: &str) -> Result<Self, CoverageError> {
        let root: Yaml =
            serde_yaml_ng::from_str(text).map_err(|error| CoverageError(error.to_string()))?;
        let root = root
            .as_mapping()
            .ok_or_else(|| CoverageError("must be a mapping".to_owned()))?;
        let mut entries = BTreeMap::new();
        for (name, operations) in root {
            let level = match name.as_str() {
                Some("probed") => Level::Probed,
                Some("verified") => Level::Verified,
                _ => return Err(CoverageError(format!("unknown level {name:?}"))),
            };
            let operations = operations
                .as_mapping()
                .ok_or_else(|| CoverageError(format!("`{level}` must be a mapping")))?;
            for (id, evidence) in operations {
                let (Some(id), Some(evidence)) = (id.as_str(), evidence.as_str()) else {
                    return Err(CoverageError(format!(
                        "`{level}`: {id:?} must name an operation and its evidence"
                    )));
                };
                if entries
                    .insert(id.to_owned(), (level, evidence.to_owned()))
                    .is_some()
                {
                    return Err(CoverageError(format!("`{id}` is listed twice")));
                }
            }
        }
        Ok(Self { entries })
    }

    /// How far this operation has been proven.
    pub fn level(&self, operation: &Operation) -> Level {
        self.entries
            .get(&operation.id)
            .map_or(Level::Documented, |(level, _)| *level)
    }

    /// Where the evidence for this operation is, when there is any.
    pub fn evidence(&self, operation: &Operation) -> Option<&str> {
        self.entries
            .get(&operation.id)
            .map(|(_, evidence)| evidence.as_str())
    }

    /// Entries that no longer say anything about this spec: an ID it does not have, spelled exactly
    /// so, and a level that is not one for the operation's method.
    pub fn problems(&self, spec: &Spec) -> Vec<String> {
        let mut problems = Vec::new();
        for (id, (level, _)) in &self.entries {
            match spec.operation(id) {
                None => problems.push(format!("`{id}` is not in the spec")),
                Some(operation) if operation.id != *id => {
                    problems.push(format!("`{id}` is spelled `{}` in the spec", operation.id));
                }
                Some(operation) => {
                    let read = operation.method == crate::spec::Method::Get;
                    if read != (*level == Level::Probed) {
                        problems.push(format!("`{id}` cannot be `{level}`"));
                    }
                }
            }
        }
        problems
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::{Dialect, load_spec};

    #[test]
    fn the_embedded_record_matches_the_embedded_spec() {
        let spec = load_spec(None, &Dialect::RBX_WEB).unwrap().spec;
        let coverage = Coverage::embedded().unwrap();
        assert_eq!(coverage.problems(&spec), Vec::<String>::new());

        let level = |id: &str| coverage.level(spec.operation(id).unwrap());
        assert_eq!(level("GET badges/v1/badges/{badgeId}"), Level::Probed);
        assert_eq!(level("PATCH badges/v1/badges/{badgeId}"), Level::Verified);
        assert_eq!(
            level("GET apis/cloud/v2/groups/{group_id}"),
            Level::Documented
        );
    }

    #[test]
    fn an_entry_that_says_nothing_about_the_spec_is_a_problem() {
        let spec = load_spec(None, &Dialect::RBX_WEB).unwrap().spec;
        let coverage = Coverage::from_yaml_str(
            "probed:\n  GET badges/v1/nothing: x\n  get badges/v1/badges/{id}: x\n  PATCH badges/v1/badges/{badgeId}: x\n",
        )
        .unwrap();
        let problems = coverage.problems(&spec).join("\n");
        for part in ["is not in the spec", "is spelled", "cannot be `probed`"] {
            assert!(problems.contains(part), "{problems}");
        }
    }

    #[test]
    fn a_record_in_another_form_is_refused() {
        for text in [
            "[]",
            "guessed: {}",
            "probed: []",
            "probed: {GET a/b: 1}",
            "probed: {GET a/b: x}\nverified: {GET a/b: x}",
        ] {
            assert!(Coverage::from_yaml_str(text).is_err(), "{text}");
        }
    }
}
