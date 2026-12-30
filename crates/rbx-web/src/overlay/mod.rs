//! YAML merge patches that correct the spec, loaded offline.
//!
//! Within one overlay, `operations` patches resolve against the incoming index,
//! then `spec` patches the resulting document. The index is rebuilt once per overlay that changes
//! something, and an overlay that fails validation is undone.
//!
//! A program built on this library can give its users patch files of its own [`Dialect`]: its own
//! header, and sections it reads itself through [`Overlay::section`].

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::Path;

use crate::spec::{Edit, Index, Operation, Spec, merge_recorded};
use serde_json::{Map, Value};
use serde_yaml_ng::{Mapping, Value as Yaml};
use thiserror::Error;

/// The words one program's patch files use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dialect {
    /// The top-level key that holds `reason`, `verified` and `issue`.
    pub header: &'static str,
    /// The key that must say `undocumented` on every operation a patch adds to the document.
    pub source_marker: &'static str,
    /// Sections beside `operations` and `spec`. Each is a mapping from a name to a merge patch that
    /// the program applies itself: it is checked and kept here, and never applied to the spec.
    pub sections: &'static [&'static str],
}

impl Dialect {
    /// The dialect of the built-in patches and of the `rbx-web` command.
    pub const RBX_WEB: Self = Self {
        header: "rbx-web-patch",
        source_marker: "x-rbx-web-source",
        sections: &[],
    };

    fn patch_sections(&self) -> Vec<&'static str> {
        let mut sections = vec!["operations", "spec"];
        sections.extend(self.sections);
        sections
    }

    /// Whether this operation is in the spec only because a patch added it: it carries this
    /// dialect's marker, or that of the built-in patches.
    pub fn is_undocumented(&self, spec: &Spec, operation: &Operation) -> bool {
        operation.transports.iter().any(|transport| {
            spec.pointer(&transport.pointer).is_some_and(|object| {
                [self.source_marker, Self::RBX_WEB.source_marker]
                    .iter()
                    .any(|marker| marked_undocumented(object, marker))
            })
        })
    }
}

impl Default for Dialect {
    fn default() -> Self {
        Self::RBX_WEB
    }
}

fn marked_undocumented(operation: &Value, marker: &str) -> bool {
    operation.get(marker).and_then(Value::as_str) == Some("undocumented")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Builtin,
    Project,
}

impl fmt::Display for Origin {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Builtin => "built-in",
            Self::Project => "project",
        })
    }
}

#[derive(Debug, Clone)]
pub struct Overlay {
    pub name: String,
    pub origin: Origin,
    pub reason: String,
    pub verified: Option<String>,
    pub issue: Option<String>,
    source: String,
    dialect: Dialect,
    operations: Option<Map<String, Value>>,
    spec: Option<Value>,
    sections: BTreeMap<&'static str, Map<String, Value>>,
}

#[derive(Debug, Error)]
pub enum OverlayError {
    #[error("overlay {name}: invalid YAML: {message}")]
    Yaml { name: String, message: String },
    #[error("overlay {name} at {location}: {message}")]
    Invalid {
        name: String,
        location: String,
        message: String,
    },
    #[error("cannot read overlays at {path}: {message}")]
    Io { path: String, message: String },
    #[error("cannot apply overlay {name}: {message}")]
    Apply { name: String, message: String },
}

impl Overlay {
    pub fn from_yaml_str(
        name: &str,
        origin: Origin,
        text: &str,
        dialect: &Dialect,
    ) -> Result<Self, OverlayError> {
        let key = dialect.header;
        let sections = dialect.patch_sections();
        let yaml: Yaml = serde_yaml_ng::from_str(text).map_err(|error| OverlayError::Yaml {
            name: name.to_owned(),
            message: error.to_string(),
        })?;
        let root = mapping(name, "$", &yaml)?;
        let mut allowed = vec![key];
        allowed.extend(&sections);
        known_keys(name, "$", root, &allowed)?;
        let header = root
            .get(key)
            .ok_or_else(|| invalid(name, key, "required header is missing"))?;
        let header = mapping(name, key, header)?;
        known_keys(name, key, header, &["reason", "verified", "issue"])?;
        let reason = header
            .get("reason")
            .and_then(Yaml::as_str)
            .filter(|reason| !reason.trim().is_empty())
            .ok_or_else(|| {
                let location = format!("{key}.reason");
                invalid(name, &location, "must be a non-empty string")
            })?;
        if !sections.iter().any(|section| root.contains_key(*section)) {
            let (last, others) = sections.split_last().unwrap_or((&"spec", &[]));
            return Err(invalid(
                name,
                "$",
                format!(
                    "at least one of {} or {last} is required",
                    others.join(", ")
                ),
            ));
        }
        let mut own = BTreeMap::new();
        for section in dialect.sections {
            if let Some(patches) = section_map(name, root, section)? {
                own.insert(*section, patches);
            }
        }
        Ok(Self {
            name: name.to_owned(),
            origin,
            reason: reason.to_owned(),
            verified: optional_string(name, header, key, "verified")?,
            issue: optional_string(name, header, key, "issue")?,
            source: name.to_owned(),
            dialect: *dialect,
            operations: section_map(name, root, "operations")?,
            spec: root
                .get("spec")
                .map(|value| json_value(name, "spec", value))
                .transpose()?,
            sections: own,
        })
    }

    /// The merge patch one of the dialect's own sections holds under `name`, not applied.
    pub fn section(&self, section: &str, name: &str) -> Option<&Value> {
        self.sections.get(section)?.get(name)
    }

    /// True when either `operations` or `spec` is present, even if empty.
    pub fn touches_spec(&self) -> bool {
        self.operations.is_some() || self.spec.is_some()
    }

    fn apply_error(&self, message: impl Into<String>) -> OverlayError {
        OverlayError::Apply {
            name: self.source.clone(),
            message: message.into(),
        }
    }
}

fn invalid(name: &str, location: &str, message: impl Into<String>) -> OverlayError {
    OverlayError::Invalid {
        name: name.to_owned(),
        location: location.to_owned(),
        message: message.into(),
    }
}

fn mapping<'a>(name: &str, location: &str, value: &'a Yaml) -> Result<&'a Mapping, OverlayError> {
    value
        .as_mapping()
        .ok_or_else(|| invalid(name, location, "must be a mapping"))
}

fn known_keys(
    name: &str,
    location: &str,
    map: &Mapping,
    allowed: &[&str],
) -> Result<(), OverlayError> {
    for key in map.keys() {
        let key = key
            .as_str()
            .ok_or_else(|| invalid(name, location, "keys must be strings"))?;
        if !allowed.contains(&key) {
            let location = if location == "$" {
                key.to_owned()
            } else {
                format!("{location}.{key}")
            };
            return Err(invalid(name, &location, format!("unknown key `{key}`")));
        }
    }
    Ok(())
}

fn optional_string(
    name: &str,
    header: &Mapping,
    header_key: &str,
    key: &str,
) -> Result<Option<String>, OverlayError> {
    header
        .get(key)
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid(name, &format!("{header_key}.{key}"), "must be a string"))
        })
        .transpose()
}

fn json_value(name: &str, location: &str, value: &Yaml) -> Result<Value, OverlayError> {
    serde_json::to_value(value)
        .map_err(|error| invalid(name, location, format!("must be JSON-compatible: {error}")))
}

fn section_map(
    name: &str,
    root: &Mapping,
    section: &str,
) -> Result<Option<Map<String, Value>>, OverlayError> {
    root.get(section)
        .map(|value| {
            let map = mapping(name, section, value)?;
            map.iter()
                .map(|(key, value)| {
                    let key = key
                        .as_str()
                        .filter(|key| !key.trim().is_empty())
                        .ok_or_else(|| invalid(name, section, "keys must be non-empty strings"))?;
                    let location = format!("{section}.{key}");
                    if section == "operations" {
                        let (id, host) = selector(key);
                        if id.is_empty() || host.is_some_and(str::is_empty) {
                            return Err(invalid(
                                name,
                                &location,
                                "expected an operation ID, optionally followed by ` @ host`",
                            ));
                        }
                    }
                    Ok((key.to_owned(), json_value(name, &location, value)?))
                })
                .collect()
        })
        .transpose()
}

// One file and one entry here is all a new built-in overlay needs.
const BUILTIN: &[(&str, &str)] = &[
    (
        "analytics-alert-create-required.yml",
        include_str!("../../overlays/analytics-alert-create-required.yml"),
    ),
    (
        "asset-create-required.yml",
        include_str!("../../overlays/asset-create-required.yml"),
    ),
    (
        "asset-scopes-are-alternatives.yml",
        include_str!("../../overlays/asset-scopes-are-alternatives.yml"),
    ),
    (
        "config-revision-skip-does-not-page.yml",
        include_str!("../../overlays/config-revision-skip-does-not-page.yml"),
    ),
    (
        "badge-reads-need-no-key.yml",
        include_str!("../../overlays/badge-reads-need-no-key.yml"),
    ),
    (
        "conditional-rule-empty-is-dropped.yml",
        include_str!("../../overlays/conditional-rule-empty-is-dropped.yml"),
    ),
    (
        "event-create-required.yml",
        include_str!("../../overlays/event-create-required.yml"),
    ),
    (
        "experiment-state-filter-not-deleted.yml",
        include_str!("../../overlays/experiment-state-filter-not-deleted.yml"),
    ),
    (
        "legacy-settings-text.yml",
        include_str!("../../overlays/legacy-settings-text.yml"),
    ),
    (
        "localization-reads-cookie.yml",
        include_str!("../../overlays/localization-reads-cookie.yml"),
    ),
    (
        "localization-scope-not-offered.yml",
        include_str!("../../overlays/localization-scope-not-offered.yml"),
    ),
    (
        "log-rule-list-status.yml",
        include_str!("../../overlays/log-rule-list-status.yml"),
    ),
    (
        "place-list-items.yml",
        include_str!("../../overlays/place-list-items.yml"),
    ),
    (
        "public-reads.yml",
        include_str!("../../overlays/public-reads.yml"),
    ),
    (
        "repository-names-roblox-allows.yml",
        include_str!("../../overlays/repository-names-roblox-allows.yml"),
    ),
    (
        "target-languages-read-cookie.yml",
        include_str!("../../overlays/target-languages-read-cookie.yml"),
    ),
    (
        "translation-quota-refresh-text.yml",
        include_str!("../../overlays/translation-quota-refresh-text.yml"),
    ),
];

/// The overlays compiled into the binary, in file-name order.
pub fn builtin() -> Result<Vec<Overlay>, OverlayError> {
    let mut files = BUILTIN.to_vec();
    files.sort_by_key(|(name, _)| *name);
    files
        .into_iter()
        .map(|(name, text)| from_file(Path::new(name), Origin::Builtin, text, &Dialect::RBX_WEB))
        .collect()
}

fn io_error(path: &Path, error: impl fmt::Display) -> OverlayError {
    OverlayError::Io {
        path: path.display().to_string(),
        message: error.to_string(),
    }
}

fn from_file(
    path: &Path,
    origin: Origin,
    text: &str,
    dialect: &Dialect,
) -> Result<Overlay, OverlayError> {
    let mut overlay = Overlay::from_yaml_str(&path.display().to_string(), origin, text, dialect)?;
    overlay.name = path
        .file_stem()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io_error(path, "file name must be valid Unicode"))?
        .to_owned();
    Ok(overlay)
}

/// Load `.yml` and `.yaml` files directly inside a directory, in file-name order.
/// A missing directory is an empty list. Other I/O errors are returned.
pub fn load_dir(
    directory: &Path,
    origin: Origin,
    dialect: &Dialect,
) -> Result<Vec<Overlay>, OverlayError> {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(directory, error)),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| io_error(directory, error))?;
        let path = entry.path();
        if matches!(
            path.extension().and_then(|extension| extension.to_str()),
            Some("yml" | "yaml")
        ) && std::fs::metadata(&path)
            .map_err(|error| io_error(&path, error))?
            .is_file()
        {
            paths.push(path);
        }
    }
    paths.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    paths
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).map_err(|error| io_error(&path, error))?;
            from_file(&path, origin, &text, dialect)
        })
        .collect()
}

/// What applying one overlay to the spec did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub name: String,
    pub origin: Origin,
    /// Whether the spec document actually changed. Use `is_stale`, rather than
    /// this flag alone: an overlay with sections of its dialect only attempts no spec change.
    pub changed: bool,
    /// False for an overlay with sections of its dialect only, whose staleness cannot be checked here.
    pub touches_spec: bool,
    pub added_operations: Vec<String>,
    /// Includes removed operations; newly added operations appear only above.
    pub changed_operations: Vec<String>,
}

impl Applied {
    /// An overlay with sections of its dialect only is never stale to the spec loader.
    pub fn is_stale(&self) -> bool {
        self.touches_spec && !self.changed
    }
}

fn selector(key: &str) -> (&str, Option<&str>) {
    key.rsplit_once(" @ ")
        .map_or((key.trim(), None), |(id, host)| {
            (id.trim(), Some(host.trim()))
        })
}

// Spec only indexes HTTP(S) DNS authorities. Match the whole host, ignoring
// case and excluding any port and base path, never a substring of the URL.
fn host(base_url: &str) -> Option<&str> {
    base_url
        .split_once("://")?
        .1
        .split('/')
        .next()?
        .split(':')
        .next()
}

/// Whether a change at `pointer` changes the object at `object`: it is that object, or in it, or
/// holds it.
fn touches(pointer: &str, object: &str) -> bool {
    let within = |inner: &str, outer: &str| {
        inner
            .strip_prefix(outer)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    within(pointer, object) || within(object, pointer)
}

/// Makes an overlay's changes to the document in place, adding each to `edits`.
fn edit(spec: &mut Spec, overlay: &Overlay, edits: &mut Vec<Edit>) -> Result<(), OverlayError> {
    let mut targets = Vec::new();
    for (key, patch) in overlay.operations.iter().flatten() {
        let (id, selected_host) = selector(key);
        let operation = spec.operation(id).ok_or_else(|| {
            overlay.apply_error(format!("operations.{key}: unknown operation `{id}`"))
        })?;
        let found = targets.len();
        for transport in &operation.transports {
            if selected_host.is_none_or(|selected| {
                host(&transport.base_url).is_some_and(|host| host.eq_ignore_ascii_case(selected))
            }) {
                targets.push((key, transport.pointer.clone(), patch));
            }
        }
        if targets.len() == found {
            return Err(overlay.apply_error(format!(
                "operations.{key}: no transport has the requested host"
            )));
        }
    }
    let document = spec.document_mut();
    for (key, pointer, patch) in targets {
        let target = document.pointer_mut(&pointer).ok_or_else(|| {
            overlay.apply_error(format!(
                "operations.{key}: missing operation object at {pointer}"
            ))
        })?;
        merge_recorded(target, patch, &pointer, edits);
    }
    if let Some(patch) = &overlay.spec {
        merge_recorded(document, patch, "", edits);
    }
    Ok(())
}

/// The new operations of a spec that was changed. Each must carry the dialect's marker.
fn added_operations(
    before: &Index,
    after: &Spec,
    overlay: &Overlay,
) -> Result<Vec<String>, OverlayError> {
    let marker = overlay.dialect.source_marker;
    let mut added = Vec::new();
    for operation in after.operations() {
        if before.operation(&operation.id).is_some() {
            continue;
        }
        for transport in &operation.transports {
            if !after
                .pointer(&transport.pointer)
                .is_some_and(|object| marked_undocumented(object, marker))
            {
                return Err(overlay.apply_error(format!(
                    "new operation `{}` at {} must carry {marker}: undocumented",
                    operation.id, transport.pointer
                )));
            }
        }
        added.push(operation.id.clone());
    }
    Ok(added)
}

/// Applies one overlay in place. The document is megabytes, so it is neither copied nor compared
/// as a whole: the edits say what changed, and undo it when the overlay fails.
fn apply_one(spec: &mut Spec, overlay: &Overlay) -> Result<Applied, OverlayError> {
    let mut applied = Applied {
        name: overlay.name.clone(),
        origin: overlay.origin,
        changed: false,
        touches_spec: overlay.touches_spec(),
        added_operations: Vec::new(),
        changed_operations: Vec::new(),
    };
    let mut edits = Vec::new();
    if let Err(error) = edit(spec, overlay, &mut edits) {
        spec.undo(edits, None);
        return Err(error);
    }
    if edits.is_empty() {
        return Ok(applied);
    }
    let before = match spec.reindex() {
        Ok(before) => before,
        Err(error) => {
            spec.undo(edits, None);
            return Err(overlay.apply_error(error.to_string()));
        }
    };
    applied.added_operations = match added_operations(&before, spec, overlay) {
        Ok(added) => added,
        Err(error) => {
            spec.undo(edits, Some(before));
            return Err(error);
        }
    };
    // A place may be changed twice, and end as it began. Its first edit holds how it began.
    let mut seen = HashSet::new();
    let changed: Vec<&str> = edits
        .iter()
        .filter(|edit| seen.insert(edit.pointer.as_str()))
        .filter(|edit| spec.pointer(&edit.pointer) != edit.original.as_ref())
        .map(|edit| edit.pointer.as_str())
        .collect();
    applied.changed = !changed.is_empty();
    for operation in &before.operations {
        match spec.operation(&operation.id) {
            Some(updated)
                if operation != updated
                    || operation.transports.iter().any(|transport| {
                        changed
                            .iter()
                            .any(|pointer| touches(pointer, &transport.pointer))
                    }) =>
            {
                applied.changed_operations.push(updated.id.clone());
            }
            None => applied.changed_operations.push(operation.id.clone()),
            _ => {}
        }
    }
    applied.changed_operations.sort();
    Ok(applied)
}

/// Apply overlays in order. A failure preserves earlier overlays and rolls back
/// every change made by the failing overlay. An overlay with sections of its dialect only also gets an
/// `Applied` record, with `touches_spec: false`, `changed: false`, and never stale.
pub fn apply_to_spec(spec: &mut Spec, overlays: &[Overlay]) -> Result<Vec<Applied>, OverlayError> {
    let mut applied = Vec::with_capacity(overlays.len());
    for overlay in overlays {
        applied.push(apply_one(spec, overlay)?);
    }
    Ok(applied)
}

#[derive(Debug)]
pub struct LoadedSpec {
    pub spec: Spec,
    pub applied: Vec<Applied>,
    pub overlays: Vec<Overlay>,
}

/// Load the pinned spec, the built-in patches, then those in the project's folder, if it has one,
/// written in `dialect`.
pub fn load_spec(
    project_patches: Option<&Path>,
    dialect: &Dialect,
) -> Result<LoadedSpec, OverlayError> {
    let mut spec = Spec::embedded().map_err(|error| OverlayError::Apply {
        name: "embedded spec".to_owned(),
        message: error.to_string(),
    })?;
    let mut overlays = builtin()?;
    if let Some(directory) = project_patches {
        overlays.extend(load_dir(directory, Origin::Project, dialect)?);
    }
    let applied = apply_to_spec(&mut spec, &overlays)?;
    Ok(LoadedSpec {
        spec,
        applied,
        overlays,
    })
}

#[cfg(test)]
mod tests;
