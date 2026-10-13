//! ElevenLabs Music client (ADR-0019).
//!
//! `POST https://api.elevenlabs.io/v1/music?output_format=mp3_44100_192`
//! with header `xi-api-key` and a JSON body; the response body is the audio
//! file. The HTTP part sits behind [`Transport`] so tests never touch the
//! network.

use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;

/// Base URL of the ElevenLabs API.
pub const API_BASE: &str = "https://api.elevenlabs.io";
/// Output format we request: MP3, 44.1 kHz, 192 kbit/s. Every plan with
/// music access may request it and our decoders read it.
pub const OUTPUT_FORMAT: &str = "mp3_44100_192";
/// File extension matching [`OUTPUT_FORMAT`].
pub const FILE_EXTENSION: &str = "mp3";
/// Where the user can read the music terms (linked from the dialog).
pub const TERMS_URL: &str = "https://elevenlabs.io/music-terms";

/// Music models the user can choose from.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Model {
    #[default]
    V2_5,
    V2,
    V1,
}

impl Model {
    /// All models, newest first (the order of the dropdown).
    pub const ALL: [Model; 3] = [Model::V2_5, Model::V2, Model::V1];

    /// The API's `model_id`.
    #[must_use]
    pub fn id(self) -> &'static str {
        match self {
            Model::V2_5 => "music_v2_5",
            Model::V2 => "music_v2",
            Model::V1 => "music_v1",
        }
    }

    /// The model with this API id.
    #[must_use]
    pub fn from_id(id: &str) -> Option<Model> {
        Model::ALL.into_iter().find(|m| m.id() == id)
    }
}

/// One track to compose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MusicRequest {
    pub prompt: String,
    pub length_ms: u64,
    pub model: Model,
    pub instrumental: bool,
}

#[derive(Serialize)]
struct Body<'a> {
    prompt: &'a str,
    music_length_ms: u64,
    model_id: &'a str,
    force_instrumental: bool,
}

impl MusicRequest {
    /// The JSON request body.
    #[must_use]
    pub fn body(&self) -> Vec<u8> {
        serde_json::to_vec(&Body {
            prompt: &self.prompt,
            music_length_ms: self.length_ms,
            model_id: self.model.id(),
            force_instrumental: self.instrumental,
        })
        .unwrap_or_default()
    }
}

/// Why a track could not be generated. The app turns each variant into a
/// translated message; the strings here are for logs only.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MusicError {
    /// The key is wrong, revoked or missing.
    #[error("invalid API key")]
    InvalidKey,
    /// Credits or quota used up.
    #[error("quota used up")]
    Quota,
    /// The plan (free tier) or the key's permissions do not include music.
    #[error("music not available with this plan or key")]
    NotInPlan,
    /// Too many requests or the service is busy.
    #[error("rate limited or busy")]
    Busy,
    /// The description was rejected (for example it names an artist). The
    /// service may suggest a rewritten description.
    #[error("description rejected")]
    RejectedPrompt { suggestion: Option<String> },
    /// The request was not valid (validation error).
    #[error("request not accepted: {0}")]
    Invalid(String),
    /// No connection, DNS, TLS or timeout.
    #[error("network: {0}")]
    Network(String),
    /// Any other answer from the service.
    #[error("service error {status}: {message}")]
    Service { status: u16, message: String },
}

/// A response: status code, `Content-Length` if known, and the body stream.
pub struct Response {
    pub status: u16,
    pub content_length: Option<u64>,
    pub body: Box<dyn Read + Send>,
}

impl fmt::Debug for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Response")
            .field("status", &self.status)
            .field("content_length", &self.content_length)
            .finish_non_exhaustive()
    }
}

/// Sends one POST. Errors are transport failures only (no connection, TLS,
/// timeout); every HTTP status comes back as a [`Response`].
pub trait Transport: Send + Sync + fmt::Debug {
    fn post(&self, url: &str, api_key: &str, body: Vec<u8>) -> Result<Response, String>;
}

/// The real transport: blocking `ureq` with rustls and the OS trust store.
#[derive(Debug)]
pub struct HttpTransport {
    agent: ureq::Agent,
}

impl HttpTransport {
    #[must_use]
    pub fn new() -> Self {
        let tls = ureq::tls::TlsConfig::builder()
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .build();
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .tls_config(tls)
            .timeout_connect(Some(Duration::from_secs(20)))
            // Composing a 5-minute track takes a while before the first byte.
            .timeout_recv_response(Some(Duration::from_secs(600)))
            .timeout_recv_body(Some(Duration::from_secs(300)))
            .user_agent(concat!("ClipForge/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        HttpTransport { agent }
    }
}

impl Default for HttpTransport {
    fn default() -> Self {
        HttpTransport::new()
    }
}

impl Transport for HttpTransport {
    fn post(&self, url: &str, api_key: &str, body: Vec<u8>) -> Result<Response, String> {
        let response = self
            .agent
            .post(url)
            .header("xi-api-key", api_key)
            .header("Content-Type", "application/json")
            .header("Accept", "audio/mpeg")
            .send(body)
            .map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let body = response.into_body();
        let content_length = body.content_length();
        Ok(Response {
            status,
            content_length,
            body: Box::new(body.into_reader()),
        })
    }
}

/// Talks to ElevenLabs Music through a [`Transport`].
#[derive(Clone, Debug)]
pub struct Client {
    transport: Arc<dyn Transport>,
    base: String,
}

impl Client {
    #[must_use]
    pub fn new(transport: Arc<dyn Transport>) -> Self {
        Client {
            transport,
            base: API_BASE.to_owned(),
        }
    }

    /// The full request URL.
    #[must_use]
    pub fn url(&self) -> String {
        format!("{}/v1/music?output_format={OUTPUT_FORMAT}", self.base)
    }

    /// Starts composing one track. On success the response body is the
    /// audio; any other status is mapped to a [`MusicError`].
    pub fn compose(&self, api_key: &str, request: &MusicRequest) -> Result<Response, MusicError> {
        let mut response = self
            .transport
            .post(&self.url(), api_key, request.body())
            .map_err(MusicError::Network)?;
        if (200..300).contains(&response.status) {
            return Ok(response);
        }
        let mut body = Vec::new();
        // Error bodies are small JSON; cap the read anyway.
        let _ = (&mut response.body).take(64 * 1024).read_to_end(&mut body);
        Err(map_error(response.status, &body))
    }
}

/// Maps an error response to a [`MusicError`]. Understands both body shapes
/// ElevenLabs uses: `{"detail":{"type","code","message","status",...}}` and
/// the older `{"detail":{"status":"invalid_api_key","message":...}}`.
#[must_use]
pub fn map_error(status: u16, body: &[u8]) -> MusicError {
    let json: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let detail = &json["detail"];
    let text = |key: &str| detail[key].as_str().unwrap_or("").to_owned();
    let (code, state) = (text("code"), text("status"));
    let is = |names: &[&str]| names.iter().any(|n| code == *n || state == *n);
    let message = match text("message") {
        m if m.is_empty() => detail.as_str().unwrap_or("").to_owned(),
        m => m,
    };

    if is(&["bad_prompt", "bad_prompt_error", "prompt_rejected"]) {
        let suggestion = detail["data"]["prompt_suggestion"]
            .as_str()
            .or_else(|| detail["prompt_suggestion"].as_str())
            .map(str::to_owned)
            .filter(|s| !s.trim().is_empty());
        return MusicError::RejectedPrompt { suggestion };
    }
    if status == 401 || is(&["invalid_api_key", "missing_api_key", "needs_authorization"]) {
        return MusicError::InvalidKey;
    }
    if status == 402 || is(&["quota_exceeded", "insufficient_credits", "payment_required"]) {
        return MusicError::Quota;
    }
    if status == 403
        || is(&[
            "feature_not_available",
            "subscription_required",
            "missing_permissions",
        ])
    {
        return MusicError::NotInPlan;
    }
    if status == 429
        || is(&[
            "too_many_concurrent_requests",
            "system_busy",
            "rate_limit_exceeded",
        ])
    {
        return MusicError::Busy;
    }
    if status == 400 || status == 422 {
        return MusicError::Invalid(message);
    }
    MusicError::Service { status, message }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::Mutex;

    #[derive(Debug, Default)]
    struct Recorder {
        sent: Mutex<Vec<(String, String, Vec<u8>)>>,
        status: u16,
        body: Vec<u8>,
    }

    impl Transport for Recorder {
        fn post(&self, url: &str, api_key: &str, body: Vec<u8>) -> Result<Response, String> {
            self.sent
                .lock()
                .unwrap()
                .push((url.to_owned(), api_key.to_owned(), body));
            Ok(Response {
                status: self.status,
                content_length: Some(self.body.len() as u64),
                body: Box::new(Cursor::new(self.body.clone())),
            })
        }
    }

    fn request() -> MusicRequest {
        MusicRequest {
            prompt: "calm piano, slow".into(),
            length_ms: 90_000,
            model: Model::V2_5,
            instrumental: true,
        }
    }

    #[test]
    fn request_matches_the_api() {
        let rec = Arc::new(Recorder {
            status: 200,
            body: b"ID3audio".to_vec(),
            ..Recorder::default()
        });
        let client = Client::new(rec.clone());
        let mut response = client.compose("sk_test", &request()).unwrap();
        let mut audio = Vec::new();
        response.body.read_to_end(&mut audio).unwrap();
        assert_eq!(audio, b"ID3audio");

        let sent = rec.sent.lock().unwrap();
        let (url, key, body) = &sent[0];
        assert_eq!(
            url,
            "https://api.elevenlabs.io/v1/music?output_format=mp3_44100_192"
        );
        assert_eq!(key, "sk_test");
        let json: serde_json::Value = serde_json::from_slice(body).unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "prompt": "calm piano, slow",
                "music_length_ms": 90000,
                "model_id": "music_v2_5",
                "force_instrumental": true
            })
        );
    }

    #[test]
    fn error_responses_become_typed_errors() {
        let rec = Arc::new(Recorder {
            status: 401,
            body: br#"{"detail":{"status":"invalid_api_key","message":"Invalid API key"}}"#
                .to_vec(),
            ..Recorder::default()
        });
        let err = Client::new(rec).compose("bad", &request()).unwrap_err();
        assert_eq!(err, MusicError::InvalidKey);
    }

    #[test]
    fn transport_failure_is_a_network_error() {
        #[derive(Debug)]
        struct Offline;
        impl Transport for Offline {
            fn post(&self, _: &str, _: &str, _: Vec<u8>) -> Result<Response, String> {
                Err("dns error".into())
            }
        }
        let err = Client::new(Arc::new(Offline))
            .compose("k", &request())
            .unwrap_err();
        assert_eq!(err, MusicError::Network("dns error".into()));
    }

    #[test]
    fn maps_status_codes() {
        assert_eq!(map_error(401, b""), MusicError::InvalidKey);
        assert_eq!(map_error(402, b"{}"), MusicError::Quota);
        assert_eq!(map_error(403, b"not json"), MusicError::NotInPlan);
        assert_eq!(map_error(429, b""), MusicError::Busy);
        assert_eq!(
            map_error(500, br#"{"detail":{"message":"boom"}}"#),
            MusicError::Service {
                status: 500,
                message: "boom".into()
            }
        );
        assert_eq!(
            map_error(422, br#"{"detail":"music_length_ms too long"}"#),
            MusicError::Invalid("music_length_ms too long".into())
        );
    }

    #[test]
    fn maps_codes_in_both_body_shapes() {
        let new_shape = br#"{"detail":{"type":"payment","code":"quota_exceeded","message":"m","status":"error"}}"#;
        assert_eq!(map_error(400, new_shape), MusicError::Quota);
        let old_shape = br#"{"detail":{"status":"insufficient_credits","message":"m"}}"#;
        assert_eq!(map_error(400, old_shape), MusicError::Quota);
        let plan = br#"{"detail":{"code":"subscription_required","message":"m"}}"#;
        assert_eq!(map_error(400, plan), MusicError::NotInPlan);
        let busy = br#"{"detail":{"status":"system_busy"}}"#;
        assert_eq!(map_error(503, busy), MusicError::Busy);
    }

    #[test]
    fn rejected_prompt_carries_the_suggestion() {
        let body = br#"{"detail":{"status":"bad_prompt","message":"names an artist","data":{"prompt_suggestion":"upbeat pop with bright synths"}}}"#;
        assert_eq!(
            map_error(400, body),
            MusicError::RejectedPrompt {
                suggestion: Some("upbeat pop with bright synths".into())
            }
        );
        let no_suggestion = br#"{"detail":{"code":"bad_prompt","message":"no"}}"#;
        assert_eq!(
            map_error(422, no_suggestion),
            MusicError::RejectedPrompt { suggestion: None }
        );
    }

    #[test]
    fn http_transport_builds_without_network() {
        let client = Client::new(Arc::new(HttpTransport::new()));
        assert!(client.url().starts_with("https://"));
    }

    #[test]
    fn models_round_trip_their_ids() {
        for m in Model::ALL {
            assert_eq!(Model::from_id(m.id()), Some(m));
        }
        assert_eq!(Model::default().id(), "music_v2_5");
        assert_eq!(Model::from_id("nope"), None);
    }
}
