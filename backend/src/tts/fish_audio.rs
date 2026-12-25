/// Voces de Fish Audio: comando de chat (sin `!`) e ID del modelo en su catálogo.
pub const VOICES: &[(&str, &str)] = &[
    ("jacinta", "72649a85fadd44a585569237c03fffd1"),
    ("chichero", "ceb5af672bfa469db574a19b056217c2"),
];
const TTS_MODEL: &str = "s2.1-pro-free";
const TTS_ENDPOINT: &str = "https://api.fish.audio/v1/tts";
const MAX_AUDIO_BYTES: usize = 4 * 1024 * 1024;

pub fn model_id(voice: &str) -> Option<&'static str> {
    VOICES
        .iter()
        .find(|(alias, _)| *alias == voice)
        .map(|(_, id)| *id)
}

fn request_body(text: &str, model_id: &str) -> serde_json::Value {
    serde_json::json!({
        "text": text,
        "reference_id": model_id,
        "format": "mp3",
        "latency": "low",
        "prosody": {
            "speed": 1.0,
            "volume": 0,
            "normalize_loudness": true
        }
    })
}

pub fn cache_identity(text: &str, model_id: &str) -> String {
    format!("fish-audio:{TTS_MODEL}:{}", request_body(text, model_id))
}

pub async fn synthesize(
    http: &reqwest::Client,
    api_key: &str,
    text: &str,
    model_id: &str,
) -> Result<Vec<u8>, String> {
    if api_key.is_empty() {
        return Err("FISH_AUDIO_API_KEY no está configurada".to_string());
    }

    let mut response = http
        .post(TTS_ENDPOINT)
        .bearer_auth(api_key)
        .header("model", TTS_MODEL)
        .json(&request_body(text, model_id))
        .send()
        .await
        .map_err(|error| format!("Fish Audio no disponible: {error}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Fish Audio respondió con estado {}",
            response.status()
        ));
    }

    if response
        .content_length()
        .is_some_and(|length| length > MAX_AUDIO_BYTES as u64)
    {
        return Err("Audio de Fish Audio demasiado grande".to_string());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("Fish Audio no pudo leer el audio: {error}"))?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_AUDIO_BYTES {
            return Err("Audio de Fish Audio demasiado grande".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.is_empty() {
        return Err("Fish Audio devolvió audio vacío".to_string());
    }

    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fish_voices_have_their_own_model_and_do_not_shadow_edge_voices() {
        assert_eq!(
            model_id("jacinta"),
            Some("72649a85fadd44a585569237c03fffd1")
        );
        assert_eq!(
            model_id("chichero"),
            Some("ceb5af672bfa469db574a19b056217c2")
        );
        assert_eq!(model_id("camila"), None);
        let mut ids = std::collections::HashSet::new();
        for &(alias, id) in VOICES {
            assert!(crate::tts::is_valid_voice(alias));
            assert!(!crate::tts::edge_tts::is_valid_voice(alias), "{alias}");
            assert!(ids.insert(id), "modelo repetido: {alias}");
        }
    }

    #[test]
    fn low_latency_request_preserves_normal_speaking_speed() {
        assert_eq!(
            request_body("Hola", "modelo"),
            serde_json::json!({
                "text": "Hola",
                "reference_id": "modelo",
                "format": "mp3",
                "latency": "low",
                "prosody": {
                    "speed": 1.0,
                    "volume": 0,
                    "normalize_loudness": true
                }
            })
        );
    }

    #[test]
    fn cache_identity_includes_model_and_synthesis_settings() {
        let identity = cache_identity("Hola", "modelo");
        assert!(identity.starts_with("fish-audio:s2.1-pro-free:"));
        let body: serde_json::Value =
            serde_json::from_str(identity.strip_prefix("fish-audio:s2.1-pro-free:").unwrap())
                .unwrap();
        assert_eq!(body, request_body("Hola", "modelo"));
        assert_ne!(identity, cache_identity("Adios", "modelo"));
        assert_ne!(identity, cache_identity("Hola", "otro"));
    }
}
