# The library

`rbx-web` is the crate the command line is built on, and [rollout](https://github.com/nightcycle/rollout) too. The [crate's README](../crates/rbx-web/README.md) has the dependency line and a first call.

## Calls

`Client::call` takes an operation's ID, its parameters, a body and options. Find IDs with `rbx-web api list` or in [the coverage table](coverage.md).

- **Parameters** are one JSON object. The client puts each where the document says it goes: path, query or header. A name matches whatever its case.
- **Bodies** are `CallBody::None`, `Json`, `Bytes` or `Multipart`.
- **The answer** is a `CallOutcome`: the status, the body, the body as JSON if it is JSON, the credential that was used, and warnings.
- **`Client::plan`** makes the same decisions and sends nothing. What it returns can be printed: credentials are redacted.
- **`Client::call_pages`** reads a list page by page until it ends, or until you have enough. `Pages::is_complete` says whether you have all of it.

Nothing is parsed into a struct. An answer is JSON, and `lenient::Reader` reads one property at a time from it: a field that is missing or of another type is a warning that names it, and not a failed call.

## Credentials

`Credentials::from_env()` reads `ROBLOX_API_KEY` and `ROBLOSECURITY`. [Authentication](authentication.md) says which is sent when.

- `with_cookie_policy(CookiePolicy::KeyOnly)` never sends the cookie.
- `CallOptions` can send no credential, or turn off the second try of a refused read.
- `env::DotEnv` adds a `.env` file: `Credentials::from_lookup(|name| dot_env.variable(name))`.
- `CredentialNames` gives the variables names of your own, for the lookup and for messages.
- `Client::required_scopes` lists the scopes an API key needs for a set of operations.
- `Client::check_api_key` and `check_cookie` try a credential with one harmless read. Build that client over `StatusOnly`, and what Roblox answers is thrown away before anything can print it.

## Sending

`http::Sender` is under every call:

- It retries what is safe to repeat. A `GET`, `PUT` or `DELETE` is sent again after a timeout or a 5xx. A `POST` or `PATCH` is not, unless you say it is safe, so nothing is made twice.
- It keeps to the rate limits in the document, and waits as long as a 429 says.
- It does the `X-CSRF-Token` handshake that cookie calls need.

`ClientError::may_have_been_carried_out` says whether a write that failed may still have happened. Read before you send it again.

`Transport` and `Clock` are traits. `http::testing` has a fake of each, so a program built on this can be tested with no network and no waiting.

## Your own patch files

`overlay::load_spec(Some(folder), &Dialect::RBX_WEB)` applies the [patch files](../crates/rbx-web/overlays/README.md) in a folder after the built-in ones. A `Dialect` of your own has its own header, and can have sections that you read with `Overlay::section`.

## The `api` commands in your own program

`rbx_web_cli::api` is `api list`, `describe` and `call` as clap arguments and a `run` function. rollout's `rollout api` is this, with rollout's credentials and patches.
