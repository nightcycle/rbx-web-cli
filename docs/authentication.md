# Authentication

There are two credentials. Use the first, and add the second only if you must.

| Credential | Variable | What it is |
|---|---|---|
| Open Cloud API key | `ROBLOX_API_KEY` | A key you create, limited to the experiences and scopes you grant. |
| `.ROBLOSECURITY` cookie | `ROBLOSECURITY` | The login cookie of a Roblox account. |

Every command other than `rbx-web api` works with the key, or needs no credential. The cookie is for the operations marked 🍪 in [the coverage table](coverage.md).

## Where to put them

Set them in your shell, or copy `.env.example` to `.env` and fill it in.

- For the cookie, use the value only, without the `.ROBLOSECURITY=` prefix.
- `rbx-web` reads `.env` from the folder you run it in, or the nearest parent folder that has one. A variable set in the shell wins over it.
- Names are matched exactly, with their case, on Windows too.
- `ROLLOUT_API_KEY` is used when `ROBLOX_API_KEY` is not set, so a [rollout](https://github.com/nightcycle/rollout) project's `.env` works as it is.
- `ROBLOX_UNIVERSE_ID` and `ROBLOX_PLACE_ID` are not credentials: they are the defaults of `--universe` and `--place`.

Create a key with [Roblox's guide](https://create.roblox.com/docs/cloud/auth/api-keys). `rbx-web auth scopes OPERATION...` lists the scopes it needs, and `rbx-web auth status` says whether your credentials work.

## Which one is used when

It is decided for each request, from what the document says the operation accepts:

1. If it accepts an API key and you set one, the key is sent.
2. Otherwise, if it needs no credential, none is sent.
3. Otherwise, if it accepts the cookie, you set one, and you did not pass `--key-only`, the cookie is sent.
4. Otherwise nothing is sent, and the error names the variable that is missing.

A request carries the key or the cookie, never both, and only to the host the document lists.

When a **read** with the key is refused (HTTP 401 or 403), it is tried again with no credential if the operation is public, and then with the cookie if it accepts one and you allow it. A warning says so. A **write** that is refused stays refused.

`rbx-web api call --dry-run` shows which credential a call would use.

## What is printed

Credentials are never printed: `[redacted]` stands where one would be, also in an error that Roblox echoes one in. `rbx-web auth status` shows neither the account's name nor its ID.

## The cookie is a full login

A key is limited to what you grant it. The cookie is not: whoever has it can act as the account, spend its Robux and change its settings.

- Pass `--key-only` where you do not need it.
- Keep it on machines you control, and out of shared CI settings.
- If it leaks, sign out of Roblox on all devices and change the password.
