# Pinned document

`openapi.json` is Roblox's OpenAPI document for its web APIs, copied unmodified from [`Roblox/creator-docs`](https://github.com/Roblox/creator-docs/blob/main/content/en-us/reference/cloud/openapi.json).

- The exact commit, date and checksum are in `pin.json`.
- The file is © Roblox Corporation and licensed under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). rbx-web redistributes it under that licence. The rest of this repository is Apache-2.0.
- Do not edit `openapi.json` by hand. Corrections belong in [patch files](../overlays/README.md).
- `cargo xtask spec-pin` updates the file and the pin together. The spec watcher (`.github/workflows/spec-watch.yml`) runs it.
