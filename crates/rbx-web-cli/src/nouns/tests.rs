#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rbx_web::overlay::{Dialect, load_spec};

use super::*;

#[test]
fn every_command_agrees_with_the_document() {
    let loaded = load_spec(None, &Dialect::RBX_WEB).unwrap();
    let found = problems(&builtin().unwrap(), &loaded.spec);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn every_command_file_is_compiled_in() {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/commands");
    let mut files: Vec<String> = std::fs::read_dir(directory)
        .unwrap()
        .filter_map(|entry| {
            let name = entry.unwrap().file_name().into_string().unwrap();
            name.strip_suffix(".yml").map(str::to_owned)
        })
        .collect();
    files.sort();
    let compiled: Vec<&str> = FILES.iter().map(|(name, _)| *name).collect();
    assert_eq!(files, compiled);
}

#[test]
fn clap_accepts_every_command() {
    for noun in builtin().unwrap() {
        command(&noun).debug_assert();
    }
}

fn problems_of(verb: &str) -> Vec<Problem> {
    let noun = parse("test", &format!("about: A.\ncommands:\n  go:\n{verb}")).unwrap();
    let loaded = load_spec(None, &Dialect::RBX_WEB).unwrap();
    problems(&[noun], &loaded.spec)
}

#[test]
fn the_check_finds_what_the_document_does_not_have() {
    for (verb, expected) in [
        (
            "    about: B.\n    op: GET badges/v1/nothing",
            "the spec has no operation `GET badges/v1/nothing`",
        ),
        (
            "    about: B.\n    op: GET badges/v1/badges/{badgeId}",
            "nothing fills the parameter `badgeId`",
        ),
        (
            "    about: B.\n    op: GET badges/v1/badges/{badgeId}\n    params: { badgeId: <b>, color: red }",
            "the operation takes no parameter `color`",
        ),
        (
            "    about: B.\n    op: GET badges/v1/badges/{badgeId}\n    params: { badgeId: <b> }\n    show: { x: /nope }",
            "the answer has no field `/nope` (x)",
        ),
        (
            "    about: B.\n    op: GET badges/v1/badges/{badgeId}\n    params: { badgeId: <b> }\n    items: /rows",
            "the answer has no list `/rows`",
        ),
        (
            "    about: B.\n    op: PATCH badges/v1/badges/{badgeId}\n    params: { badgeId: <b> }\n    body: json\n    options: { a: { to: /nope, about: C. } }",
            "the request has no field `/nope`",
        ),
        (
            "    about: B.\n    op: PATCH badges/v1/badges/{badgeId}\n    params: { badgeId: <b> }\n    body: json\n    options: { b: { to: /name, about: C. } }",
            "`b` is named twice",
        ),
    ] {
        let found = problems_of(verb);
        assert!(
            found
                .iter()
                .any(|problem| problem.command == "test go" && problem.message == expected),
            "{expected}: {found:?}"
        );
    }
}

#[test]
fn a_mistake_in_a_file_is_an_error_that_names_it() {
    for (text, expected) in [
        ("about: A.\ncommands: {}\nextra: 1", "unknown key"),
        ("commands: {}", "`about` is missing"),
        (
            "about: A.\ncommands: { go: { about: B. } }",
            "`op` is missing",
        ),
        (
            "about: A.\ncommands: { go: { about: B., op: X, body: xml } }",
            "unknown body `xml`",
        ),
        (
            "about: A.\ncommands: { go: { about: B., op: X, params: { a: $nope } } }",
            "unknown value `$nope`",
        ),
        (
            "about: A.\ncommands: { go: { about: B., op: X, show: { a: b } } }",
            "must be a pointer",
        ),
    ] {
        let error = parse("test", text).unwrap_err();
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

#[test]
fn a_place_in_a_request_is_read_from_how_it_is_written() {
    assert_eq!(parse_target("/a/b"), Ok(Target::Body("/a/b".to_owned())));
    assert_eq!(parse_target("name"), Ok(Target::Field("name".to_owned())));
    assert_eq!(
        parse_target("request:/a"),
        Ok(Target::FieldJson("request".to_owned(), "/a".to_owned()))
    );
    assert_eq!(parse_target("?q"), Ok(Target::Parameter("q".to_owned())));
    assert!(parse_target("request:a").is_err());
}

/// The README promises it: these commands never need the cookie.
#[test]
fn every_command_works_with_an_api_key_or_no_credential() {
    use rbx_web::spec::Access;
    let loaded = load_spec(None, &Dialect::RBX_WEB).unwrap();
    for noun in builtin().unwrap() {
        for verb in noun.verbs {
            for op in verb.operations() {
                let access = loaded.spec.operation(op).unwrap().access();
                assert!(
                    matches!(access, Access::ApiKey | Access::Public),
                    "{} {}: {op}",
                    noun.name,
                    verb.name
                );
            }
        }
    }
}
