//! Pausa a Groq após falhas, para não atrasar cada mensagem durante uma indisponibilidade.
//! Estado em memória, por endereço; reinicia com o processo.
use super::groq::Failure;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

#[derive(Default)]
struct State {
    failures: u32,
    until: Option<Instant>,
}

static STATE: LazyLock<Mutex<HashMap<String, State>>> = LazyLock::new(Mutex::default);

pub fn open(url: &str) -> bool {
    STATE
        .lock()
        .ok()
        .and_then(|s| s.get(url).and_then(|s| s.until))
        .is_some_and(|until| Instant::now() < until)
}

pub fn success(url: &str) {
    if let Ok(mut s) = STATE.lock() {
        s.remove(url);
    }
}

pub fn failure(url: &str, failure: Failure) {
    let Ok(mut all) = STATE.lock() else { return };
    let state = all.entry(url.to_string()).or_default();
    let pause = match failure {
        Failure::RateLimited(after) => Some(after.unwrap_or(Duration::from_secs(30))),
        Failure::Auth(_) => Some(Duration::from_secs(300)),
        Failure::Timeout | Failure::Connect | Failure::Server(_) => {
            state.failures += 1;
            (state.failures >= 3).then(|| Duration::from_secs(60))
        }
        _ => None,
    };
    if let Some(p) = pause {
        state.until = Some(Instant::now() + p);
    }
}
