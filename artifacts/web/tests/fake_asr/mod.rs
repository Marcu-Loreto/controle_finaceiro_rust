//! Groq simulada e whisper-cli falso, usados pelos testes de ASR.
#![allow(dead_code)]
use axum::{Router, extract::Multipart, http::StatusCode, routing::post};
use casa_em_dia::{
    config::Config,
    integrations::asr::settings::{AsrSettings, Mode, Secret},
};
use std::{
    collections::HashMap,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use super::common::config;

pub const KEY: &str = "gsk_chave-falsa-que-nao-pode-vazar";
pub const OGG: &[u8] = include_bytes!("../fixtures/gasto_ptbr.ogg");
pub const SAID: &str = "Gastei R$ 150 no supermercado com o Pix";

#[derive(Default)]
pub struct Seen {
    pub calls: Vec<HashMap<String, String>>,
    pub auth: Vec<String>,
}

/// Groq simulada: responde sempre o mesmo status e corpo, com atraso opcional.
pub async fn fake(status: u16, body: &'static str, delay_ms: u64) -> (String, Arc<Mutex<Seen>>) {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let log = seen.clone();
    let handler = move |headers: axum::http::HeaderMap, mut form: Multipart| {
        let log = log.clone();
        async move {
            let mut fields = HashMap::new();
            while let Some(f) = form.next_field().await.unwrap() {
                let name = f.name().unwrap().to_string();
                if name == "file" {
                    fields.insert("file_name".into(), f.file_name().unwrap().to_string());
                    let bytes = f.bytes().await.unwrap();
                    fields.insert("file_len".into(), bytes.len().to_string());
                } else {
                    fields.insert(name, f.text().await.unwrap());
                }
            }
            {
                let mut s = log.lock().unwrap();
                s.calls.push(fields);
                s.auth
                    .push(headers["authorization"].to_str().unwrap().to_string());
            }
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            (
                StatusCode::from_u16(status).unwrap(),
                [("content-type", "application/json")],
                body,
            )
        }
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/transcriptions", listener.local_addr().unwrap());
    let app = Router::new().route("/transcriptions", post(handler));
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

pub async fn ok() -> (String, Arc<Mutex<Seen>>) {
    fake(
        200,
        r#"{"text":"  Gastei R$ 150   no supermercado com o Pix ","x_groq":{"id":"a"},"extra":1}"#,
        0,
    )
    .await
}

/// whisper-cli falso que registra cada execução.
pub struct Whisper {
    dir: tempfile::TempDir,
}
impl Whisper {
    pub fn new(script: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("whisper-cli");
        let mut f = std::fs::File::create(&bin).unwrap();
        writeln!(
            f,
            "#!/bin/sh\necho \"$@\" >> \"{}/runs\"\n{script}",
            dir.path().display()
        )
        .unwrap();
        f.set_permissions(std::fs::Permissions::from_mode(0o755))
            .unwrap();
        std::fs::write(dir.path().join("ggml-falso.bin"), "x").unwrap();
        Self { dir }
    }
    pub fn path(&self, name: &str) -> String {
        self.dir.path().join(name).display().to_string()
    }
    pub fn runs(&self) -> Vec<String> {
        std::fs::read_to_string(PathBuf::from(self.path("runs")))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}
pub fn local_says() -> Whisper {
    Whisper::new("echo ' gastei vinte reais de lanche no pix'")
}

pub fn config_with(mode: Option<Mode>, url: &str, w: &Whisper) -> Config {
    let mut c = config(String::new());
    c.whisper_bin = Some(w.path("whisper-cli"));
    c.whisper_model = Some(w.path("ggml-falso.bin"));
    c.asr = AsrSettings {
        mode,
        cloud_enabled: true,
        groq_key: Some(Secret(KEY.into())),
        groq_url: url.into(),
        ..Default::default()
    };
    c
}
