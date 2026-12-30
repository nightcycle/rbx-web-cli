//! Roblox's web APIs, called by operation ID.
//!
//! Roblox publishes one OpenAPI document for its Open Cloud and legacy web APIs. This library reads
//! that document at run time, so every operation in it can be called without a line of code written
//! for it, and an operation Roblox changes is corrected by a patch file and not by a release.
//!
//! | Module | Job |
//! |---|---|
//! | [`spec`] | The document: its operations, and the differences between two versions of it. |
//! | [`overlay`] | Patch files that correct the document, the ones built in and your own. |
//! | [`http`] | One request, sent well: retries, rate limits, the CSRF handshake, redaction. |
//! | [`client`] | Calls an operation by ID: chooses the host and the credential, decodes the answer. |
//! | [`lenient`] | Reads JSON one property at a time, with warnings instead of failures. |
//! | [`env`](mod@env) | Finds credentials: the process's variables by exact name, then `.env`. |
//! | [`coverage`] | Which operations have been run against Roblox, and how far. |
//!
//! Each layer knows only the ones above it in this table, and can be used without the rest.
//!
//! ```no_run
//! use rbx_web::client::{CallBody, CallOptions, Credentials};
//! use serde_json::json;
//!
//! # async fn example() -> Result<(), Box<dyn std::error::Error>> {
//! let client = rbx_web::connect("my-tool/1.0", Credentials::from_env())?;
//! let params = json!({ "universeId": "1234567" });
//! let answer = client
//!     .call(
//!         "GET badges/v1/universes/{universeId}/badges",
//!         params.as_object().ok_or("not an object")?,
//!         CallBody::None,
//!         &CallOptions::default(),
//!     )
//!     .await?;
//! println!("{:?}", answer.json);
//! # Ok(())
//! # }
//! ```

pub mod client;
pub mod coverage;
pub mod env;
pub mod http;
pub mod lenient;
pub mod overlay;
pub mod spec;

use std::sync::Arc;
use std::time::Duration;

use thiserror::Error;

/// The commit, dates and checksum of the document this build carries: `spec/pin.json`.
pub const PIN: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/spec/pin.json"));

/// How long [`connect`] gives one request.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

/// A client over the real network and the real clock.
pub type LiveClient = client::Client<http::ReqwestTransport, http::SystemClock>;

/// Why [`connect`] could not make a client.
#[derive(Debug, Error)]
pub enum ConnectError {
    #[error(transparent)]
    Spec(#[from] overlay::OverlayError),
    #[error("cannot build the HTTP client: {0}")]
    Http(#[from] http::TransportError),
}

/// A client with the defaults: the document this build carries with the built-in patches, the usual
/// retries, and redirects followed on the same host only.
///
/// Build the parts yourself with [`client::Client::new`] for patches, a transport, a clock or a
/// retry policy of your own.
pub fn connect(
    user_agent: &str,
    credentials: client::Credentials,
) -> Result<LiveClient, ConnectError> {
    let loaded = overlay::load_spec(None, &overlay::Dialect::RBX_WEB)?;
    let transport = http::ReqwestTransport::new(user_agent, REQUEST_TIMEOUT)?;
    let sender = http::Sender::new(
        transport,
        http::SystemClock::new(),
        http::RetryPolicy::default(),
    );
    Ok(client::Client::new(
        Arc::new(loaded.spec),
        sender,
        credentials,
    ))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    /// The pin says which file this is. A file edited by hand, or checked out with other line
    /// endings, is not that file.
    #[test]
    fn the_pin_is_the_checksum_of_the_document() {
        use sha2::{Digest, Sha256};
        let document = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/spec/openapi.json"));
        let pin: serde_json::Value = serde_json::from_str(super::PIN).unwrap();
        assert_eq!(pin["sha256"], format!("{:x}", Sha256::digest(document)));
    }
}
