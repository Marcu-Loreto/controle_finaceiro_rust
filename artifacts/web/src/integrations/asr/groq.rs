//! Groq Speech-to-Text: só o áudio e os parâmetros do modelo saem daqui.
use super::settings::{AsrSettings, Secret};
use reqwest::{StatusCode, header, multipart, redirect};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Failure {
    Timeout,
    Connect,
    RateLimited(Option<Duration>),
    Server(u16),
    Auth(u16),
    Rejected(u16),
    InvalidResponse,
    Empty,
}

impl Failure {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Connect => "connection",
            Self::RateLimited(_) => "rate_limited",
            Self::Server(_) => "server_error",
            Self::Auth(_) => "configuration_auth",
            Self::Rejected(_) => "request_rejected",
            Self::InvalidResponse => "invalid_response",
            Self::Empty => "empty_transcript",
        }
    }
    pub fn status(self) -> Option<u16> {
        match self {
            Self::RateLimited(_) => Some(429),
            Self::Server(s) | Self::Auth(s) | Self::Rejected(s) => Some(s),
            _ => None,
        }
    }
}

#[derive(serde::Deserialize)]
struct Reply {
    text: String,
}

fn client(s: &AsrSettings) -> Result<&reqwest::Client, Failure> {
    if let Some(c) = s.client.get() {
        return Ok(c);
    }
    let built = reqwest::Client::builder()
        .connect_timeout(s.groq_connect_timeout)
        .redirect(redirect::Policy::none())
        .https_only(s.groq_url.starts_with("https://"))
        .build()
        .map_err(|_| Failure::Connect)?;
    Ok(s.client.get_or_init(|| built))
}

pub async fn request(
    s: &AsrSettings,
    key: &Secret,
    audio: Vec<u8>,
    name: &'static str,
    limit: Duration,
) -> Result<String, Failure> {
    let part = multipart::Part::bytes(audio).file_name(name);
    let form = multipart::Form::new()
        .part("file", part)
        .text("model", s.groq_model.clone())
        .text("language", s.language.clone())
        .text("response_format", "json")
        .text("temperature", "0");
    let send_error = |e: reqwest::Error| {
        if e.is_timeout() {
            Failure::Timeout
        } else {
            Failure::Connect
        }
    };
    let res = client(s)?
        .post(&s.groq_url)
        .bearer_auth(&key.0)
        .timeout(limit)
        .multipart(form)
        .send()
        .await
        .map_err(send_error)?;
    let status = res.status();
    if !status.is_success() {
        let retry_after = res
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v >= 0.0)
            .map(|v| Duration::from_secs_f64(v.min(300.0)));
        // O corpo do erro é descartado: pode conter dados enviados ou detalhes da conta.
        return Err(match status {
            StatusCode::TOO_MANY_REQUESTS => Failure::RateLimited(retry_after),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Failure::Auth(status.as_u16()),
            s if s.is_server_error() => Failure::Server(s.as_u16()),
            s => Failure::Rejected(s.as_u16()),
        });
    }
    let reply: Reply = res.json().await.map_err(|e| {
        if e.is_timeout() {
            Failure::Timeout
        } else {
            Failure::InvalidResponse
        }
    })?;
    Ok(reply.text)
}
