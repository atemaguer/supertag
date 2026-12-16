//! The Trigger endpoint: `POST <gateway>/triggers/<id>`, where another system wakes a Tag.
//!
//! The Gateway reads the Trigger from the Control Plane, checks the body's HMAC-SHA256 in
//! `X-SuperTag-Signature` (`sha256=` and hex) against the Trigger's secret, from a file on this
//! machine or a credential in the Gateway's credential store, and delivers the event. The Control Plane records it, applies the filter and
//! deduplication, and queues the Tag's turn; the Gateway answers `202 Accepted` as soon as it is
//! recorded, or `409 Conflict` with the reason when the Trigger's Project takes no new turn. The
//! secret never leaves this machine.
//!
//! The endpoint shares the Gateway's listener with its gRPC services: [`TriggerIngress`] is a
//! layer in front of them. It also refuses every other HTTP/1 request, so gRPC stays on HTTP/2.
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};

use anyhow::Context as _;
use bytes::Bytes;
use hmac::{Hmac, Mac};
use http::{HeaderMap, Method, StatusCode, Version};
use http_body_util::BodyExt;
use sha2::Sha256;
use supertag_credential_vault::CredentialVault;
use supertag_protocol::{
    MAX_MESSAGE_BYTES, MAX_TRIGGER_EVENT_BYTES, TRIGGER_SIGNATURE_HEADER, TriggerSecret,
    negotiation::ProtocolChannel,
    v2::{
        DeliverTriggerEventRequest, GetTriggerRequest, Trigger, TriggerDeliveryOutcome,
        triggers_client::TriggersClient,
    },
};
use tonic::{Code, body::Body};
use tower_layer::Layer;
use tower_service::Service;

/// The largest secret the Gateway reads.
const MAX_SECRET_BYTES: u64 = 4096;
/// The shortest secret it accepts, after surrounding whitespace.
const MIN_SECRET_BYTES: usize = 16;
const CALL_DEADLINE: Duration = Duration::from_secs(10);

/// The Trigger ID a request path names: its last two segments are `triggers` and the ID, so the
/// endpoint works under a path prefix such as `/gateway`.
pub fn trigger_id(path: &str) -> Option<&str> {
    let path = path.split(['?', '#']).next()?;
    let (rest, id) = path.rsplit_once('/')?;
    (rest.ends_with("/triggers") || rest == "/triggers")
        .then_some(id)
        .filter(|id| supertag_protocol::valid_resource_id(id))
}

/// Whether a request path is the Trigger endpoint, for listeners that decide before HTTP parses.
pub fn is_trigger_path(path: &str) -> bool {
    trigger_id(path).is_some() || source_id(path).is_some()
}

fn source_id(path: &str) -> Option<&str> {
    let (prefix, id) = path.rsplit_once('/')?;
    (prefix.ends_with("/event-sources") && supertag_protocol::valid_resource_id(id)).then_some(id)
}

/// The signature header's value for `body` under `secret`.
pub fn sign(secret: &[u8], body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC takes any key length");
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// Whether `headers` carry exactly one valid signature of `body` under `secret`, compared in
/// constant time.
fn verify(headers: &HeaderMap, body: &[u8], secret: &[u8]) -> bool {
    let mut values = headers.get_all(TRIGGER_SIGNATURE_HEADER).iter();
    let (Some(value), None) = (values.next(), values.next()) else {
        return false;
    };
    let Some(signature) = value
        .to_str()
        .ok()
        .and_then(|value| value.trim().strip_prefix("sha256="))
    else {
        return false;
    };
    let mut bytes = [0u8; 32];
    if hex::decode_to_slice(signature, &mut bytes).is_err() {
        return false;
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret).expect("HMAC takes any key length");
    mac.update(body);
    mac.verify_slice(&bytes).is_ok()
}

/// Reads a Trigger's secret from where `reference` names it (see [`TriggerSecret`]): a file on
/// this machine, or a credential in the credential store this process's environment selects.
pub async fn read_secret(reference: &str) -> anyhow::Result<Vec<u8>> {
    match TriggerSecret::parse(reference) {
        Some(TriggerSecret::File(path)) => read_secret_file(path).await,
        Some(TriggerSecret::Credential(name)) => {
            credential_secret(&CredentialVault::from_process_environment()?, name).await
        }
        None => anyhow::bail!("the Trigger names neither a secret file nor a credential"),
    }
}

/// Reads a secret file: a regular file of at most 4 KB whose content, without surrounding
/// whitespace, is at least 16 bytes.
pub async fn read_secret_file(path: &str) -> anyhow::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt as _;
    let file = tokio::fs::File::open(path).await?;
    anyhow::ensure!(
        file.metadata().await?.is_file(),
        "the Trigger secret file is not a regular file"
    );
    let mut bytes = Vec::new();
    file.take(MAX_SECRET_BYTES + 1)
        .read_to_end(&mut bytes)
        .await?;
    checked_secret(&bytes)
}

/// Reads the `secret` field of the credential `name` in `vault`, held to the same limits as a
/// secret file.
pub async fn credential_secret(vault: &CredentialVault, name: &str) -> anyhow::Result<Vec<u8>> {
    let credential = vault
        .resolve(name)
        .await?
        .with_context(|| format!("the credential store holds no credential {name}"))?;
    let secret = credential
        .get(TriggerSecret::CREDENTIAL_FIELD)
        .with_context(|| {
            format!(
                "credential {name} has no {} field",
                TriggerSecret::CREDENTIAL_FIELD
            )
        })?;
    checked_secret(secret.as_bytes())
}

fn checked_secret(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    anyhow::ensure!(
        bytes.len() as u64 <= MAX_SECRET_BYTES,
        "the Trigger secret is larger than 4 KB"
    );
    let secret = bytes.trim_ascii().to_vec();
    anyhow::ensure!(
        secret.len() >= MIN_SECRET_BYTES,
        "the Trigger secret holds fewer than 16 bytes"
    );
    Ok(secret)
}

/// The Trigger endpoint, as a layer in front of the Gateway's gRPC services.
#[derive(Clone)]
pub struct TriggerIngress {
    channel: ProtocolChannel,
    token: String,
}

impl TriggerIngress {
    /// Calls the Control Plane over `channel` as the Gateway whose credential is `token`.
    pub fn new(channel: ProtocolChannel, token: String) -> Self {
        Self { channel, token }
    }

    fn request<T>(&self, message: T) -> Result<tonic::Request<T>, tonic::Status> {
        let mut request = supertag_protocol::authenticated_request(message, &self.token, None)?;
        request.set_timeout(CALL_DEADLINE);
        Ok(request)
    }

    fn client(&self) -> TriggersClient<ProtocolChannel> {
        TriggersClient::new(self.channel.clone())
            .max_decoding_message_size(MAX_MESSAGE_BYTES)
            .max_encoding_message_size(MAX_MESSAGE_BYTES)
    }

    async fn trigger(&self, id: &str) -> Result<Trigger, http::Response<Body>> {
        let request = self
            .request(GetTriggerRequest {
                trigger_id: id.into(),
            })
            .map_err(|_| reply(StatusCode::INTERNAL_SERVER_ERROR, "error"))?;
        match self.client().get(request).await {
            Ok(trigger) => Ok(trigger.into_inner()),
            Err(status) if status.code() == Code::NotFound => {
                Err(reply(StatusCode::NOT_FOUND, "not_found"))
            }
            Err(_) => Err(reply(StatusCode::BAD_GATEWAY, "unavailable")),
        }
    }

    /// Answers one request for the Trigger `id`.
    async fn handle(
        self,
        id: String,
        is_source: bool,
        request: http::Request<Body>,
    ) -> http::Response<Body> {
        if request.method() != Method::POST {
            return reply(StatusCode::METHOD_NOT_ALLOWED, "method_not_allowed");
        }
        let (parts, body) = request.into_parts();
        let body = match http_body_util::Limited::new(body, MAX_TRIGGER_EVENT_BYTES)
            .collect()
            .await
        {
            Ok(body) => body.to_bytes(),
            Err(_) => return reply(StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
        };
        if is_source {
            let Ok(req) = self.request(GetTriggerRequest {
                trigger_id: id.clone(),
            }) else {
                return reply(StatusCode::INTERNAL_SERVER_ERROR, "error");
            };
            let source = match self.client().get_source(req).await {
                Ok(source) => source.into_inner(),
                Err(e) if e.code() == Code::NotFound => {
                    return reply(StatusCode::NOT_FOUND, "not_found");
                }
                Err(_) => return reply(StatusCode::BAD_GATEWAY, "unavailable"),
            };
            let Ok(secret) = read_secret(&source.secret).await else {
                return reply(StatusCode::SERVICE_UNAVAILABLE, "secret_unavailable");
            };
            if !verify(&parts.headers, &body, &secret) {
                return reply(StatusCode::UNAUTHORIZED, "bad_signature");
            }
            let Ok(req) = self.request(supertag_protocol::v2::PublishEventRequest {
                source: id,
                revision: source.revision,
                body: body.to_vec(),
            }) else {
                return reply(StatusCode::INTERNAL_SERVER_ERROR, "error");
            };
            return match self.client().publish(req).await {
                Ok(r) => reply(
                    StatusCode::ACCEPTED,
                    if r.into_inner().duplicate {
                        "duplicate"
                    } else {
                        "accepted"
                    },
                ),
                Err(e) if e.code() == Code::InvalidArgument => {
                    reply(StatusCode::BAD_REQUEST, "invalid_event")
                }
                Err(e) if e.code() == Code::FailedPrecondition => {
                    reply(StatusCode::CONFLICT, "conflict")
                }
                Err(_) => reply(StatusCode::BAD_GATEWAY, "unavailable"),
            };
        }
        let trigger = match self.trigger(&id).await {
            Ok(trigger) => trigger,
            Err(response) => return response,
        };
        if !trigger.enabled {
            return reply(StatusCode::NOT_FOUND, "disabled");
        }
        let secret = match read_secret(&trigger.secret).await {
            Ok(secret) => secret,
            Err(error) => {
                // terminal-safe: control characters are removed from the path and the error.
                eprintln!(
                    "Trigger {id} refused an event: its secret {} could not be read: {error}",
                    crate::sanitized(&trigger.secret),
                    error = crate::sanitized(&error.to_string()),
                );
                return reply(StatusCode::SERVICE_UNAVAILABLE, "secret_unavailable");
            }
        };
        let signature_valid = verify(&parts.headers, &body, &secret);
        self.deliver(id, body, signature_valid).await
    }

    async fn deliver(self, id: String, body: Bytes, signature_valid: bool) -> http::Response<Body> {
        let Ok(request) = self.request(DeliverTriggerEventRequest {
            trigger_id: id,
            body: body.to_vec(),
            signature_valid,
        }) else {
            return reply(StatusCode::INTERNAL_SERVER_ERROR, "error");
        };
        match self.client().deliver(request).await {
            Ok(delivery) => {
                let delivery = delivery.into_inner();
                match delivery.outcome() {
                    TriggerDeliveryOutcome::BadSignature => {
                        reply(StatusCode::UNAUTHORIZED, "bad_signature")
                    }
                    TriggerDeliveryOutcome::Accepted => reply(StatusCode::ACCEPTED, "accepted"),
                    TriggerDeliveryOutcome::Filtered => reply(StatusCode::ACCEPTED, "filtered"),
                    TriggerDeliveryOutcome::Duplicate => reply(StatusCode::ACCEPTED, "duplicate"),
                    // Recorded, and no turn queued: the Trigger's Project takes none.
                    TriggerDeliveryOutcome::Refused => {
                        refusal(StatusCode::CONFLICT, "refused", &delivery.reason)
                    }
                    TriggerDeliveryOutcome::Unspecified => {
                        reply(StatusCode::BAD_GATEWAY, "unavailable")
                    }
                }
            }
            Err(status) => match status.code() {
                Code::NotFound => reply(StatusCode::NOT_FOUND, "not_found"),
                Code::FailedPrecondition => reply(StatusCode::NOT_FOUND, "disabled"),
                Code::InvalidArgument => reply(StatusCode::BAD_REQUEST, "invalid_json"),
                _ => reply(StatusCode::BAD_GATEWAY, "unavailable"),
            },
        }
    }
}

/// A small JSON answer: `{"delivery": OUTCOME}`, or `{"error": REASON}` for a refusal.
fn reply(status: StatusCode, outcome: &str) -> http::Response<Body> {
    refusal(status, outcome, "")
}

/// [`reply`], with why in `reason` when the Control Plane recorded it.
fn refusal(status: StatusCode, outcome: &str, reason: &str) -> http::Response<Body> {
    let key = if status.is_success() {
        "delivery"
    } else {
        "error"
    };
    let mut body = serde_json::json!({ key: outcome });
    if !reason.is_empty() {
        body["reason"] = reason.into();
    }
    let body = body.to_string();
    let mut response = http::Response::new(Body::new(
        http_body_util::Full::new(Bytes::from(body)).map_err(|never| match never {}),
    ));
    *response.status_mut() = status;
    response.headers_mut().insert(
        http::header::CONTENT_TYPE,
        http::HeaderValue::from_static("application/json"),
    );
    response
}

impl<S> Layer<S> for TriggerIngress {
    type Service = TriggerService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        TriggerService {
            inner,
            ingress: self.clone(),
        }
    }
}

#[derive(Clone)]
pub struct TriggerService<S> {
    inner: S,
    ingress: TriggerIngress,
}

type BoxFuture<R, E> = Pin<Box<dyn Future<Output = Result<R, E>> + Send>>;

impl<S> Service<http::Request<Body>> for TriggerService<S>
where
    S: Service<http::Request<Body>, Response = http::Response<Body>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Send + 'static,
{
    type Response = http::Response<Body>;
    type Error = S::Error;
    type Future = BoxFuture<Self::Response, S::Error>;

    fn poll_ready(&mut self, context: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(context)
    }

    fn call(&mut self, request: http::Request<Body>) -> Self::Future {
        let source = source_id(request.uri().path());
        if let Some(id) = source.or_else(|| trigger_id(request.uri().path())) {
            let is_source = source.is_some();
            let id = id.to_owned();
            let ingress = self.ingress.clone();
            return Box::pin(async move { Ok(ingress.handle(id, is_source, request).await) });
        }
        // gRPC is HTTP/2 only; the listener accepts HTTP/1 for Triggers alone.
        if request.version() < Version::HTTP_2 {
            return Box::pin(async { Ok(reply(StatusCode::NOT_FOUND, "not_found")) });
        }
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        Box::pin(async move { inner.call(request).await })
    }
}

#[cfg(test)]
mod tests {
    use supertag_credential_vault::{CredentialValue, FileCredentialVault};

    use super::*;

    #[test]
    fn the_endpoint_is_the_last_two_path_segments() {
        assert_eq!(trigger_id("/triggers/ci-failures"), Some("ci-failures"));
        assert_eq!(trigger_id("/gateway/triggers/ci"), Some("ci"));
        assert_eq!(trigger_id("/triggers/ci?x=1"), Some("ci"));
        assert_eq!(trigger_id("/triggers/"), None);
        assert_eq!(trigger_id("/triggers/CI"), None);
        assert_eq!(trigger_id("/mytriggers/ci"), None);
        assert_eq!(trigger_id("/triggers/ci/more"), None);
        assert_eq!(
            trigger_id("/supertag.runtime.v2.Triggers/Get"),
            None,
            "a gRPC path is never the endpoint"
        );
    }

    #[test]
    fn signatures_verify_once_and_exactly() {
        let secret = b"0123456789abcdef0123";
        let body = br#"{"id":"1"}"#;
        let headers = |values: &[String]| {
            let mut headers = HeaderMap::new();
            for value in values {
                headers.append(TRIGGER_SIGNATURE_HEADER, value.parse().unwrap());
            }
            headers
        };
        let good = sign(secret, body);
        assert!(verify(&headers(std::slice::from_ref(&good)), body, secret));
        assert!(!verify(
            &headers(std::slice::from_ref(&good)),
            b"{}",
            secret
        ));
        assert!(!verify(
            &headers(&[good.clone(), good.clone()]),
            body,
            secret
        ));
        assert!(!verify(&headers(&[]), body, secret));
        assert!(!verify(
            &headers(&[good.trim_start_matches("sha256=").to_owned()]),
            body,
            secret
        ));
        assert!(!verify(
            &headers(&[sign(b"another secret!!", body)]),
            body,
            secret
        ));
    }

    #[tokio::test]
    async fn secrets_are_short_regular_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("secret");
        std::fs::write(&path, "  0123456789abcdef\n").unwrap();
        let path = path.to_str().unwrap();
        assert_eq!(read_secret(path).await.unwrap(), b"0123456789abcdef");
        std::fs::write(path, "short\n").unwrap();
        assert!(read_secret(path).await.is_err());
        std::fs::write(path, vec![b'a'; 5000]).unwrap();
        assert!(read_secret(path).await.is_err());
        assert!(
            read_secret(directory.path().to_str().unwrap())
                .await
                .is_err()
        );
        assert!(read_secret("secret").await.is_err());
    }

    #[tokio::test]
    async fn secrets_are_read_from_a_credential() {
        let directory = tempfile::tempdir().unwrap();
        let vault = CredentialVault::File(FileCredentialVault::new(
            directory.path().join("gateway-credentials.json"),
        ));
        let store = |id: &str, field: &str, value: &str| {
            let value = CredentialValue::from([(field.to_owned(), value.to_owned())]);
            let (vault, id) = (&vault, id.to_owned());
            async move { vault.store(&id, &value).await.unwrap() }
        };
        store("trigger/ci", "secret", " 0123456789abcdef\n").await;
        assert_eq!(
            credential_secret(&vault, "trigger/ci").await.unwrap(),
            b"0123456789abcdef"
        );
        let missing = credential_secret(&vault, "trigger/other")
            .await
            .unwrap_err();
        assert!(missing.to_string().contains("no credential trigger/other"));
        store("trigger/short", "secret", "short").await;
        assert!(credential_secret(&vault, "trigger/short").await.is_err());
        store("trigger/field", "token", "0123456789abcdef").await;
        let unnamed = credential_secret(&vault, "trigger/field")
            .await
            .unwrap_err();
        assert!(unnamed.to_string().contains("no secret field"), "{unnamed}");
    }
}
