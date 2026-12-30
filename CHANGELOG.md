# Changelog

## 0.1.0 (2026-12-30)

The first version. The library is the web layer of [rollout](https://github.com/nightcycle/rollout) 0.11.1, moved here so that rollout and other programs can share it.

- `rbx-web api`: list, describe and call every operation in Roblox's OpenAPI document, with forms and paging.
- Commands for experiences, places, badges, passes, products, assets, data stores, events, secrets, messages, users and groups.
- `rbx-web auth`: check your credentials, and list the scopes a key needs.
- Patches are applied in place, which makes loading the document several times faster than in rollout 0.11.1.
