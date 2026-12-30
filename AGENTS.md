# Working on rbx-web

| Path | What it is |
|---|---|
| `crates/rbx-web` | The library: the document, patches, HTTP, client, lenient reading. |
| `crates/rbx-web-cli` | The `rbx-web` command. `api` is public, for rollout. |
| `crates/rbx-web-cli/commands/` | One YAML file for each noun. [Its format](crates/rbx-web-cli/commands/README.md). |
| `crates/rbx-web/overlays/` | Corrections to Roblox's document. [Their format](crates/rbx-web/overlays/README.md). |
| `crates/rbx-web/coverage/checked.yml` | Which operations have been run against Roblox. |
| `xtask` | `cargo xtask`: the contract check, the coverage tables, the pin. |

## Rules

- **API knowledge is data.** An endpoint's path, fields and quirks go in a command file or a patch, not in Rust. No structs for Roblox's answers.
- **Never panic outside tests.** Clippy denies `unwrap`, `expect` and `panic!`.
- **Protect credentials.** None in code, tests, fixtures, logs or commit messages. Never print one: tests check that output is redacted.
- **Tests do not use the network.** Use `http::testing`.
- **Do not raise a level in `checked.yml` because the document says so.** Someone must have made the call, and the entry says where that is recorded.
- **Do not make a call that changes something on Roblox** without the owner's go-ahead.
- **rollout depends on this.** Changing what a public item does, or the words of an error it shows, changes rollout. Its tests are the check.

## Before you finish

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo xtask contract
cargo xtask coverage --check
```

## Releasing

1. Set `version` in `Cargo.toml` under `[workspace.package]`, and in the two internal dependencies below it. Run `cargo check`, so that `Cargo.lock` follows. Update the tag in the two dependency lines (`README.md` and `crates/rbx-web/README.md`), and `CHANGELOG.md`.
2. Push a tag `v<version>`. The release workflow checks it, builds the archives and drafts a release.
3. Look at the draft and publish it. Rokit sees only published releases.
4. Move rollout to the new tag, and run its tests.

Roblox's document moves in the same way: the watcher opens a pull request with the new pin. rollout gets it with the next release.
