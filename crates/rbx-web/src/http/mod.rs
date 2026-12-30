//! One HTTP request, sent well: retries, rate limits, CSRF handling and secret redaction.
//!
//! See `docs/library.md`.

mod clock;
mod rate_limit;
mod secret;
mod sender;
pub mod testing;
mod transport;
mod types;

pub use clock::{Clock, SystemClock};
pub use rate_limit::{RateLimit, RateLimiter};
pub use secret::{Secret, redact};
pub use sender::{Answer, RetryPolicy, SendError, SendOptions, Sender};
pub use transport::{Redirects, ReqwestTransport, Transport};
pub use types::{Body, HttpRequest, HttpResponse, Method, ParseMethodError, TransportError};
