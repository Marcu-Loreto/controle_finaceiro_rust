//! Adaptador da Evolution API, versão fixada. Contratos conferidos no código-fonte da tag (ver docs/API.md).
use crate::config::Config;
use anyhow::{Context, bail};
use base64::Engine;
use serde_json::{Value, json};
use std::time::Duration;

pub const VERSION: &str = "2.3.8";

#[derive(Debug, PartialEq)]
pub struct Inbound {
    pub instance: String,
    pub chat_id: String,
    pub external_id: String,
    pub phone: String,
    pub kind: &'static str,
    pub body: Option<String>,
    pub media: Option<Value>,
}

fn phone_of(jid: &str) -> Option<String> {
    let user = jid.strip_suffix("@s.whatsapp.net")?.split(':').next()?;
    ((8..=15).contains(&user.len()) && user.chars().all(|c| c.is_ascii_digit()))
        .then(|| user.to_string())
}

/// `Ok(None)` = evento ignorado (grupo, status, própria, sem identidade confiável...). `Err` = esquema inválido.
pub fn parse_webhook(v: &Value, instance: &str) -> Result<Option<Inbound>, &'static str> {
    let event = v.get("event").and_then(Value::as_str).ok_or("sem evento")?;
    let got = v
        .get("instance")
        .and_then(Value::as_str)
        .ok_or("sem instância")?;
    if event != "messages.upsert" || got != instance {
        return Ok(None);
    }
    let key = v.pointer("/data/key").ok_or("sem chave")?;
    let id = key
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or("sem id")?;
    if key.get("fromMe").and_then(Value::as_bool) != Some(false) {
        return Ok(None);
    }
    let jid = key
        .get("remoteJid")
        .and_then(Value::as_str)
        .ok_or("sem remetente")?;
    // Identificador opaco (@lid) só vale quando a própria API fornece o número em remoteJidAlt.
    let phone = match phone_of(jid) {
        Some(p) => p,
        None if jid.ends_with("@lid") => match key
            .get("remoteJidAlt")
            .and_then(Value::as_str)
            .and_then(phone_of)
        {
            Some(p) => p,
            None => return Ok(None),
        },
        None => return Ok(None), // grupos (@g.us), status@broadcast, newsletters
    };
    let message = v.pointer("/data/message").ok_or("sem mensagem")?;
    let text = message
        .get("conversation")
        .or_else(|| message.pointer("/extendedTextMessage/text"))
        .and_then(Value::as_str);
    let (kind, body, media) = if let Some(t) = text {
        if t.len() > 2000 {
            return Err("texto longo demais");
        }
        ("text", Some(t.to_string()), None)
    } else if let Some(audio) = message.get("audioMessage") {
        // Guarda apenas o necessário para o adaptador recuperar a mídia.
        (
            "audio",
            None,
            Some(
                json!({"key": {"id": id, "remoteJid": jid, "fromMe": false}, "message": {"audioMessage": audio}}),
            ),
        )
    } else {
        return Ok(None);
    };
    Ok(Some(Inbound {
        instance: got.to_string(),
        chat_id: format!("{phone}@s.whatsapp.net"),
        external_id: id.to_string(),
        phone,
        kind,
        body,
        media,
    }))
}

pub fn audio_seconds(media: &Value) -> Option<u64> {
    let s = media.pointer("/message/audioMessage/seconds")?;
    s.as_u64()
        .or_else(|| s.as_str().and_then(|v| v.parse().ok()))
}

pub struct Client {
    http: reqwest::Client,
    base: String,
    key: String,
    instance: String,
}

impl Client {
    pub fn from_config(cfg: &Config) -> Option<Self> {
        let base = cfg.evolution_url.clone()?.trim_end_matches('/').to_string();
        let key = cfg.evolution_api_key.clone()?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .ok()?;
        Some(Self {
            http,
            base,
            key,
            instance: cfg.instance.clone(),
        })
    }

    async fn post(&self, path: &str, body: Value) -> anyhow::Result<reqwest::Response> {
        let res = self
            .http
            .post(format!("{}/{path}/{}", self.base, self.instance))
            .header("apikey", &self.key)
            .json(&body)
            .send()
            .await
            .map_err(|e| e.without_url())?;
        if !res.status().is_success() {
            bail!("Evolution respondeu HTTP {}", res.status().as_u16());
        }
        Ok(res)
    }

    /// POST /message/sendText/{instance}
    pub async fn send_text(&self, phone: &str, text: &str) -> anyhow::Result<()> {
        self.post("message/sendText", json!({"number": phone, "text": text}))
            .await
            .map(drop)
    }

    /// POST /webhook/set/{instance}
    pub async fn set_webhook(&self, url: &str, secret: &str) -> anyhow::Result<()> {
        let body = json!({"webhook": {"enabled": true, "url": url, "headers": {"X-Webhook-Secret": secret}, "byEvents": false, "base64": false, "events": ["MESSAGES_UPSERT"]}});
        self.post("webhook/set", body).await.map(drop)
    }

    /// POST /chat/getBase64FromMediaMessage/{instance}
    pub async fn media(&self, message: &Value, max_bytes: usize) -> anyhow::Result<Vec<u8>> {
        let mut res = self
            .post(
                "chat/getBase64FromMediaMessage",
                json!({"message": message, "convertToMp4": false}),
            )
            .await?;
        let limit = max_bytes * 2 + 4096;
        let mut raw = Vec::new();
        while let Some(chunk) = res.chunk().await? {
            if raw.len() + chunk.len() > limit {
                bail!("mídia acima do limite");
            }
            raw.extend_from_slice(&chunk);
        }
        let v: Value = serde_json::from_slice(&raw)?;
        let b64 = v
            .get("base64")
            .and_then(Value::as_str)
            .context("resposta sem base64")?;
        Ok(base64::engine::general_purpose::STANDARD.decode(b64)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ev(jid: &str, from_me: bool, extra: Value) -> Value {
        let mut key = json!({"remoteJid": jid, "fromMe": from_me, "id": "ABC"});
        if let Some(o) = extra.as_object() {
            key.as_object_mut().unwrap().extend(o.clone());
        }
        json!({"event": "messages.upsert", "instance": "casa", "data": {"key": key, "message": {"conversation": "saldo"}}})
    }
    #[test]
    fn filters_untrusted_events() {
        let ok = parse_webhook(
            &ev("5511999990000@s.whatsapp.net", false, json!({})),
            "casa",
        )
        .unwrap()
        .unwrap();
        assert_eq!(ok.phone, "5511999990000");
        for (jid, me) in [
            ("1203630@g.us", false),
            ("status@broadcast", false),
            ("5511999990000@s.whatsapp.net", true),
            ("998877@lid", false),
        ] {
            assert_eq!(
                parse_webhook(&ev(jid, me, json!({})), "casa"),
                Ok(None),
                "{jid}"
            );
        }
        let alt = parse_webhook(
            &ev(
                "998877@lid",
                false,
                json!({"remoteJidAlt": "5511999990000@s.whatsapp.net"}),
            ),
            "casa",
        )
        .unwrap();
        assert_eq!(alt.unwrap().phone, "5511999990000");
        assert_eq!(
            parse_webhook(
                &ev("5511999990000@s.whatsapp.net", false, json!({})),
                "outra"
            ),
            Ok(None)
        );
        assert!(parse_webhook(&json!({"event": "messages.upsert"}), "casa").is_err());
    }
}
