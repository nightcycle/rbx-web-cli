//! Tries the credentials with one harmless read each.

use serde_json::{Map, Value, json};

use super::{AuthUsed, CallBody, CallOptions, Client, ClientError, CookiePolicy};
use crate::http::{Clock, HttpRequest, HttpResponse, Method, Transport, TransportError};

const API_KEY_CHECK_OP: &str = "GET apis/cloud/v2/universes/{universeId}";
const COOKIE_CHECK_OP: &str = "GET users/v1/users/authenticated";

/// What came of trying one credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    Ok(String),
    Failed(String),
    NotRun(String),
}

impl Check {
    /// `{"status": "ok" | "failed" | "notRun", "message": ...}`.
    pub fn to_json(&self) -> Value {
        let (status, message) = match self {
            Self::Ok(message) => ("ok", message),
            Self::Failed(message) => ("failed", message),
            Self::NotRun(message) => ("notRun", message),
        };
        json!({
            "status": status,
            "message": message,
        })
    }
}

/// A transport for checking credentials: it sends GET requests only and gives back the status alone.
///
/// The answer to such a check can name the account the credential belongs to, and an error can echo
/// the credential, so bodies, headers and the text of transport errors are thrown away here, before
/// anything can print them.
#[derive(Debug, Clone)]
pub struct StatusOnly<T>(pub T);

impl<T: Transport> Transport for StatusOnly<T> {
    /// A wrapper answers for the transport it wraps: it does not make a request any shorter.
    fn request_limit(&self) -> std::time::Duration {
        self.0.request_limit()
    }

    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        if request.method != Method::Get {
            return Err(TransportError::Other(
                "a credential check only permits GET requests".to_owned(),
            ));
        }
        let response = self.0.send(request).await.map_err(|error| match error {
            TransportError::Timeout => TransportError::Timeout,
            TransportError::Connect(_) => {
                TransportError::Connect("credential check could not connect".to_owned())
            }
            TransportError::Other(_) => {
                TransportError::Other("credential check could not be sent".to_owned())
            }
        })?;
        Ok(HttpResponse {
            status: response.status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: if response.is_success() {
                b"{}".to_vec()
            } else {
                br#"{"message":"credential check failed"}"#.to_vec()
            },
        })
    }
}

impl<T: Transport, C: Clock> Client<T, C> {
    /// Try the API key: `GET apis/cloud/v2/universes/{universeId}` for `universe`.
    ///
    /// `Ok` says the experience is readable. A 401 says the key is not valid. A 403 or 404 says the
    /// key works but cannot see this experience. No other credential is tried, so the answer is the
    /// key's own. Make the client over [`StatusOnly`] to be sure nothing else is shown.
    pub async fn check_api_key(&self, universe: &str) -> Check {
        if self.credentials.api_key.is_none() {
            return Check::NotRun(format!("{} is not set", self.credentials.names.api_key));
        }
        let mut params = Map::new();
        params.insert("universeId".to_owned(), Value::String(universe.to_owned()));
        match self.check_call(API_KEY_CHECK_OP, &params).await {
            Ok(_) => Check::Ok(format!("experience {universe} is readable")),
            Err(ClientError::Http { status: 401, .. }) => {
                Check::Failed("API key is not valid (HTTP 401)".to_owned())
            }
            Err(ClientError::Http {
                status: status @ (403 | 404),
                ..
            }) => Check::Failed(format!(
                "API key works, but cannot see experience {universe} (HTTP {status})"
            )),
            Err(other) => Check::Failed(other.to_string()),
        }
    }

    /// Try the cookie: `GET users/v1/users/authenticated`. `Ok` says it is valid, and does not say
    /// whose it is. A 401 says it is not valid or has expired.
    pub async fn check_cookie(&self) -> Check {
        if self.cookie_policy == CookiePolicy::KeyOnly {
            return Check::NotRun("cookie auth is disabled (key-only)".to_owned());
        }
        if self.credentials.cookie.is_none() {
            return Check::NotRun(format!("{} is not set", self.credentials.names.cookie));
        }
        match self.check_call(COOKIE_CHECK_OP, &Map::new()).await {
            Ok(_) => Check::Ok("cookie is valid".to_owned()),
            Err(ClientError::Http { status: 401, .. }) => {
                Check::Failed("cookie is not valid or has expired (HTTP 401)".to_owned())
            }
            Err(other) => Check::Failed(other.to_string()),
        }
    }

    async fn check_call(
        &self,
        operation: &str,
        params: &Map<String, Value>,
    ) -> Result<AuthUsed, ClientError> {
        let options = CallOptions {
            no_fallback: true,
            ..CallOptions::default()
        };
        self.call(operation, params, CallBody::None, &options)
            .await
            .map(|outcome| outcome.auth)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::client::{Credentials, Secret};
    use crate::http::testing::{FakeClock, FakeTransport};
    use crate::http::{RetryPolicy, Sender};
    use crate::spec::Spec;

    const KEY: &str = "sk-check-key";
    const COOKIE: &str = "check-cookie";

    fn client(transport: &FakeTransport) -> Client<StatusOnly<FakeTransport>, FakeClock> {
        let sender = Sender::new(
            StatusOnly(transport.clone()),
            FakeClock::new(),
            RetryPolicy {
                max_attempts: 1,
                ..RetryPolicy::default()
            },
        );
        let credentials = Credentials {
            api_key: Some(Secret::new(KEY)),
            cookie: Some(Secret::new(COOKIE)),
            ..Credentials::none()
        };
        Client::new(Arc::new(Spec::embedded().unwrap()), sender, credentials)
    }

    #[tokio::test]
    async fn each_status_of_the_key_and_the_cookie_is_told() {
        for (status, key, cookie) in [
            (200, "experience 7 is readable", "cookie is valid"),
            (401, "not valid", "not valid or has expired"),
            (404, "works, but cannot see experience 7", "HTTP 404"),
        ] {
            let transport = FakeTransport::new();
            transport.push_json(status, json!({}));
            transport.push_json(status, json!({}));
            let client = client(&transport);
            let shown = format!("{:?}", client.check_api_key("7").await);
            assert!(shown.contains(key), "{status}: {shown}");
            let shown = format!("{:?}", client.check_cookie().await);
            assert!(shown.contains(cookie), "{status}: {shown}");
            // One request each: no other way in is tried.
            assert_eq!(transport.requests().len(), 2);
        }
    }

    #[tokio::test]
    async fn a_check_shows_neither_the_account_nor_an_echoed_credential() {
        for status in [200, 401, 500] {
            let transport = FakeTransport::new();
            for _ in 0..2 {
                transport.push_json(
                    status,
                    json!({"name": "PrivateName", "message": format!("{KEY} {COOKIE}")}),
                );
            }
            let client = client(&transport);
            let shown = format!(
                "{:?} {:?}",
                client.check_api_key("7").await,
                client.check_cookie().await
            );
            for private in ["PrivateName", KEY, COOKIE] {
                assert!(!shown.contains(private), "{status}: {shown}");
            }
        }
    }

    #[tokio::test]
    async fn only_a_get_is_sent_and_only_the_status_comes_back() {
        let transport = FakeTransport::new();
        for method in [Method::Post, Method::Patch, Method::Put, Method::Delete] {
            let request = HttpRequest::new(method, "https://example.invalid");
            let error = StatusOnly(transport.clone())
                .send(&request)
                .await
                .unwrap_err();
            assert!(error.to_string().contains("only permits GET"), "{error}");
        }
        assert!(transport.requests().is_empty());

        transport.push_response(
            403,
            vec![("x-csrf-token".to_owned(), "token".to_owned())],
            "PrivateName",
        );
        let request = HttpRequest::new(Method::Get, "https://example.invalid");
        let response = StatusOnly(transport).send(&request).await.unwrap();
        assert_eq!(response.status, 403);
        assert_eq!(response.headers.len(), 1);
        assert_eq!(response.headers[0].0, "content-type");
        assert!(!String::from_utf8_lossy(&response.body).contains("PrivateName"));
    }

    #[tokio::test]
    async fn an_unset_credential_is_named_as_the_program_names_it_and_nothing_is_sent() {
        let transport = FakeTransport::new();
        let sender = Sender::new(transport.clone(), FakeClock::new(), RetryPolicy::default());
        let mut names = crate::client::CredentialNames::DEFAULT;
        names.api_key = "MY_KEY".into();
        let client = Client::new(
            Arc::new(Spec::embedded().unwrap()),
            sender,
            Credentials::none().with_names(names),
        );
        assert_eq!(
            client.check_api_key("7").await,
            Check::NotRun("MY_KEY is not set".to_owned())
        );
        let client = client.with_cookie_policy(CookiePolicy::KeyOnly);
        assert!(matches!(client.check_cookie().await, Check::NotRun(_)));
        assert!(transport.requests().is_empty());
    }
}
