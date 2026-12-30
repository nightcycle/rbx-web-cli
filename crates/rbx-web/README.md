# rbx-web

Roblox's web APIs from Rust, called by operation ID.

Roblox publishes one OpenAPI document for its Open Cloud and legacy web APIs. This library carries that document and reads it at run time, so every operation in it can be called, with no code written or generated for each.

```toml
[dependencies]
rbx-web = { git = "https://github.com/nightcycle/rbx-web-cli", tag = "v0.1.0" }
```

```rust,no_run
use rbx_web::client::{CallBody, CallOptions, Credentials};
use serde_json::json;

# async fn example() -> Result<(), Box<dyn std::error::Error>> {
let client = rbx_web::connect("my-tool/1.0", Credentials::from_env())?;
let params = json!({ "universeId": "1234567" });
let answer = client
    .call(
        "GET badges/v1/universes/{universeId}/badges",
        params.as_object().ok_or("not an object")?,
        CallBody::None,
        &CallOptions::default(),
    )
    .await?;
println!("{:?}", answer.json);
# Ok(())
# }
```

See [the library guide](https://github.com/nightcycle/rbx-web-cli/blob/main/docs/library.md), and [the coverage table](https://github.com/nightcycle/rbx-web-cli/blob/main/docs/coverage.md) for every operation.

The code is Apache-2.0. The document in `spec/` is © Roblox Corporation, under CC-BY-4.0. This is not a Roblox product.
