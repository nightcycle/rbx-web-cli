# Commands as data

Each file is one noun: `badge.yml` is `rbx-web badge`. Nothing about a Roblox endpoint is written in Rust, so a new command, or a fix to one, is a change here. `cargo xtask contract` (and a test) checks every file against the pinned document: the operation exists, its path parameters are filled, and every field sent or shown is one the document has.

```yaml
about: Badges of an experience.
commands:
  view:
    about: Show one badge.
    op: GET badges/v1/badges/{badgeId}        # an operation ID; see `rbx-web api list`
    params: { badgeId: <badge> }              # what fills each parameter
    show: { id: /id, name: /name }            # printed as `id: ...` lines, or as a table with `items`
```

| Key | Meaning |
|---|---|
| `op` | The operation. |
| `params` | Parameter name to value. `<name>` is a positional argument, `$universe` and `$place` are `--universe` and `--place` (or `ROBLOX_UNIVERSE_ID` and `ROBLOX_PLACE_ID`), anything else is sent as written. |
| `items` | Pointer to the rows of a list. The command then reads pages up to `--limit` rows and prints a table. |
| `show` | Label to pointer: in each row with `items`, else in the answer. Without it the answer is printed as JSON. |
| `body` | `json`, `form` (multipart) or `file` (the positional argument `<file>` is the body). |
| `options` | Flag to `{ to, about, type, required, default }`. `type` is `string` (the default), `integer`, `boolean`, `json` or `file`. |
| `arguments` | Positional argument to `{ to, about, type }`, for arguments that go in the body. |
| `fixed` | Where to value, for what is always sent. |
| `mask` | The parameter that lists the body members sent, for a Cloud v2 update. |
| `one-of` | Flags of which exactly one must be given. |
| `wait` | A long-running operation: the call that says whether it is done. |
| `confirm` | Why the command is not run without `--yes`. |

`to` is a pointer into a JSON body (`/price`), a form field (`name`), a pointer into a form field that holds JSON (`request:/displayName`), or a parameter (`?versionType`).
