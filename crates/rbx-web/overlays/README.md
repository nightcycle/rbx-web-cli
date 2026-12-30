# Patch files

Roblox's document is generated, and wrong in places. Each file here corrects one thing, says why, and is applied when the document is loaded. A project can add its own: the CLI reads `.rbx-web/patches` (or `--patches DIR`), and the library reads the folder given to `load_spec`. Those are applied after the ones here.

```yaml
rbx-web-patch:
  reason: The document asks for a cookie. The read answered 200 with no credential.
  verified: 2026-12-01                # optional: the day it was seen
  issue: https://example.com/issue/1  # optional
operations:
  "GET badges/v1/badges/{badgeId} @ badges.roblox.com":
    security: []
spec:
  components:
    schemas:
      Example: { type: object }
```

- `rbx-web-patch.reason` is required. An unknown key is an error, and so is a file with neither `operations` nor `spec`.
- Each patch is a [JSON merge patch](https://www.rfc-editor.org/rfc/rfc7386) written in YAML: objects merge, `null` removes a member, and an array replaces the array.
- A key of `operations` is anything `rbx-web api describe` accepts. ` @ host` limits it to one host of an operation that has several. An operation or host that does not exist is an error.
- `spec` is applied to the whole document, after `operations`. A new operation must carry `x-rbx-web-source: undocumented`.
- Files are applied in the order of their names. A file that fails changes nothing, and stops the command.

`rbx-web patch check` lists the patches, and exits 1 when one no longer changes anything and can be deleted. `rbx-web api describe` says which patches changed an operation.

To add a file here, also name it in `BUILTIN` in `src/overlay/mod.rs`.

## Another program's patch files

A program built on this library can have its own header, marker and sections: see `overlay::Dialect`. rollout's files start with `rollout-patch`, and have a `resources` section that rollout reads itself.
