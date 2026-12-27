use crate::{chat, kick::ingest::role as kick_role, platform::Platform, state::AppState};
use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rsa::{
    pkcs1v15::{Signature, VerifyingKey},
    pkcs8::DecodePublicKey,
    signature::Verifier,
    RsaPublicKey,
};
use sha2::Sha256;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::{sync::Semaphore, task::JoinSet};

// Public verification key published by Kick; this is not a secret.
// Fallback only: at startup the current key is fetched from Kick (it can rotate).
const KICK_PUBLIC_KEY: &str =
    "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA0C0tthITvk/EjIxCGCko\nYrxM7eqP4GDnUyP4BnfgJ9yaHqniNfraxTKeRv7TGkOOZviow2zcx/YP9waURfHd\ncZOHU+EKA3lSFdMpezLiDGaym+FxR0iXAFZXE9VBdCCOyBeK81/m3mGScGVBNumt\n6pGCZYU9DCn5oqnC6RC5pUnlHnJp+TOXW6z8Silr4Y81a/66b0FAJ6EGUVXmXXgP\nFXQRTmJcLM4EgCXfNXLwExzr2MtowBwp5PYD6Usl7uZcnMIPutPdXJ0JnvqrztFC\nQTvrGMxzKLKLcKQTG159jfHGJ4wKSeenvwXN8jaVJAtW7wRAooRRT8Kho7Axe8jp\nqQIDAQAB\n-----END PUBLIC KEY-----";

pub fn public_key() -> RsaPublicKey {
    RsaPublicKey::from_public_key_pem(KICK_PUBLIC_KEY).expect("valid Kick public key")
}

/// Descarga la clave vigente de Kick; si falla, usa la incluida en el binario.
pub async fn fetch_public_key(http: &reqwest::Client, api: &str) -> RsaPublicKey {
    let fetched = async {
        let json: serde_json::Value = http
            .get(format!("{api}/public-key"))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
            .json()
            .await
            .ok()?;
        RsaPublicKey::from_public_key_pem(json["data"]["public_key"].as_str()?).ok()
    }
    .await;
    match fetched {
        Some(key) => {
            tracing::info!("[Webhook] Clave pública de Kick actualizada");
            key
        }
        None => {
            tracing::warn!("[Webhook] No se pudo descargar la clave de Kick; usando la incluida");
            public_key()
        }
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Result<&'a str, StatusCode> {
    headers
        .get(name)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .ok_or(StatusCode::UNAUTHORIZED)
}

pub fn verify(
    key: &RsaPublicKey,
    headers: &HeaderMap,
    body: &[u8],
    now: i64,
) -> Result<String, StatusCode> {
    let id = header(headers, "Kick-Event-Message-Id")?;
    if id.len() > 128 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let timestamp = header(headers, "Kick-Event-Message-Timestamp")?;
    let sent = chrono::DateTime::parse_from_rfc3339(timestamp)
        .map_err(|_| StatusCode::UNAUTHORIZED)?
        .timestamp();
    if now.abs_diff(sent) > 300 {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let signature = STANDARD
        .decode(header(headers, "Kick-Event-Signature")?)
        .map_err(|_| StatusCode::UNAUTHORIZED)?;
    let signature =
        Signature::try_from(signature.as_slice()).map_err(|_| StatusCode::UNAUTHORIZED)?;
    let mut message = format!("{id}.{timestamp}.").into_bytes();
    message.extend_from_slice(body);
    VerifyingKey::<Sha256>::new(key.clone())
        .verify(&message, &signature)
        .map_err(|_| StatusCode::UNAUTHORIZED)?;
    Ok(id.to_owned())
}

pub async fn receive(
    State(app): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> StatusCode {
    let now = chrono::Utc::now().timestamp();
    let id = match verify(&app.webhook_key, &headers, &body, now) {
        Ok(id) => id,
        Err(status) => {
            tracing::warn!("[Webhook] Firma rechazada ({status})");
            app.metrics
                .webhook_rejected
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            return status;
        }
    };
    let event_type = match header(&headers, "Kick-Event-Type") {
        Ok(value) => value,
        Err(status) => {
            return status;
        }
    };
    if serde_json::from_slice::<serde_json::Value>(&body).is_err() {
        return StatusCode::BAD_REQUEST;
    }
    let Ok(payload) = String::from_utf8(body.to_vec()) else {
        return StatusCode::BAD_REQUEST;
    };
    match
        sqlx
            ::query(
                "INSERT INTO webhook_events (platform,message_id,received_at,payload,event_type) VALUES ('kick',$1,$2,$3,$4) ON CONFLICT DO NOTHING"
            )
            .bind(id)
            .bind(now)
            .bind(payload)
            .bind(event_type)
            .execute(&app.db).await
    {
        Ok(result) => {
            tracing::info!("[Webhook] Evento recibido: {event_type}");
            app.metrics.webhook_received.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if result.rows_affected() == 0 { app.metrics.webhook_duplicates.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
            app.inbox.notify_one();
            StatusCode::OK
        }
        Err(e) => {
            tracing::error!("[Webhook] No se pudo guardar evento: {e}");
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
}

/// Eventos que se procesan a la vez. Cada uno retiene una conexión de PostgreSQL mientras corre
/// y puede pedir otra para guardar la cola, así que deben sobrar conexiones del pool (5).
const MAX_PARALLEL_EVENTS: usize = 3;
/// Eventos pendientes que se leen por consulta.
const BATCH: i64 = 100;
/// Respaldo por si un evento llega sin aviso (lo guardó otra instancia durante un despliegue).
const IDLE_POLL: Duration = Duration::from_secs(5);
/// Espera antes de reintentar tras un fallo o una fila bloqueada por otra instancia.
const RETRY: Duration = Duration::from_millis(250);

/// Carril de un evento: su plataforma y el ID del broadcaster.
type Lane = (String, u64);

struct Event {
    platform: String,
    id: String,
    kind: String,
    json: serde_json::Value,
}

/// Durable inbox: acknowledge after insertion, process and retry after a crash. Los eventos de
/// un canal van en orden y de uno en uno; los de canales distintos no se esperan entre sí.
pub async fn worker(app: Arc<AppState>) {
    let slots = Arc::new(Semaphore::new(MAX_PARALLEL_EVENTS));
    // Al salir de la función se cancelan los carriles: sus filas quedan pendientes.
    let mut lanes = JoinSet::new();
    let mut busy: HashMap<tokio::task::Id, Lane> = HashMap::new();
    let mut next_cleanup = tokio::time::Instant::now();
    loop {
        let found = tokio::select! {
            _ = app.shutdown.cancelled() => return,
            found = pending(&app, &mut next_cleanup) => found,
        };
        let wait = match found {
            Ok(events) => {
                for (lane, events) in events {
                    // Un carril ocupado se retoma al terminar, para no alterar su orden.
                    if !busy.values().any(|active| *active == lane) {
                        let task = lanes.spawn(run_lane(app.clone(), slots.clone(), events));
                        busy.insert(task.id(), lane);
                    }
                }
                IDLE_POLL
            }
            Err(e) => {
                tracing::error!("[Webhook] Inbox: {e}");
                RETRY
            }
        };
        tokio::select! {
            _ = app.shutdown.cancelled() => return,
            _ = app.inbox.notified() => {}
            _ = tokio::time::sleep(wait) => {}
            Some(done) = lanes.join_next_with_id() => {
                let id = match done {
                    Ok((id, ())) => id,
                    Err(e) => {
                        tracing::error!("[Webhook] Evento interrumpido: {e}");
                        tokio::time::sleep(RETRY).await;
                        e.id()
                    }
                };
                busy.remove(&id);
            }
        }
    }
}

/// Eventos pendientes agrupados por canal, cada grupo en orden de llegada.
async fn pending(
    app: &AppState,
    next_cleanup: &mut tokio::time::Instant,
) -> Result<HashMap<Lane, Vec<Event>>, sqlx::Error> {
    if tokio::time::Instant::now() >= *next_cleanup {
        sqlx::query("DELETE FROM webhook_events WHERE processed AND received_at < $1")
            .bind(chrono::Utc::now().timestamp() - 86400)
            .execute(&app.db)
            .await?;
        *next_cleanup = tokio::time::Instant::now() + Duration::from_secs(300);
    }
    let rows = sqlx::query_as::<_, (String, String, String, String)>(
        "SELECT platform,message_id,payload,event_type FROM webhook_events WHERE NOT processed ORDER BY received_at,message_id LIMIT $1",
    )
    .bind(BATCH)
    .fetch_all(&app.db)
    .await?;
    let mut lanes: HashMap<Lane, Vec<Event>> = HashMap::new();
    for (platform, id, payload, kind) in rows {
        let json: serde_json::Value = serde_json::from_str(&payload).expect("validated inbox JSON");
        let broadcaster = match Platform::from_db(&platform) {
            Some(Platform::Twitch) => crate::twitch::ingest::broadcaster_id(&json),
            _ => broadcaster_id(&json),
        };
        lanes
            .entry((platform.clone(), broadcaster.unwrap_or(0)))
            .or_default()
            .push(Event {
                platform,
                id,
                kind,
                json,
            });
    }
    Ok(lanes)
}

async fn run_lane(app: Arc<AppState>, slots: Arc<Semaphore>, events: Vec<Event>) {
    for event in &events {
        // El turno se pide por evento: un canal con muchos mensajes no acapara los lugares.
        let Ok(slot) = slots.acquire().await else {
            return;
        };
        let done = process_once(&app, event).await;
        drop(slot);
        match done {
            Ok(true) => {}
            Ok(false) => return tokio::time::sleep(RETRY).await,
            Err(e) => {
                tracing::error!("[Webhook] Inbox: {e}");
                return tokio::time::sleep(RETRY).await;
            }
        }
    }
}

/// Procesa el evento con su fila bloqueada; `false` si otra instancia lo tiene o ya lo procesó.
async fn process_once(app: &Arc<AppState>, event: &Event) -> Result<bool, sqlx::Error> {
    let mut transaction = app.db.begin().await?;
    let locked = sqlx::query(
        "SELECT 1 FROM webhook_events WHERE platform=$1 AND message_id=$2 AND NOT processed FOR UPDATE SKIP LOCKED",
    )
    .bind(&event.platform)
    .bind(&event.id)
    .fetch_optional(&mut *transaction)
    .await?;
    if locked.is_none() {
        return Ok(false);
    }
    match Platform::from_db(&event.platform) {
        Some(Platform::Kick) => process(app, &event.kind, &event.json).await,
        Some(Platform::Twitch) => {
            crate::twitch::ingest::process(app, &event.kind, &event.json).await
        }
        None => tracing::warn!(
            "[Webhook] Plataforma desconocida {}: {}",
            event.platform,
            event.kind
        ),
    }
    sqlx::query("UPDATE webhook_events SET processed=TRUE WHERE platform=$1 AND message_id=$2")
        .bind(&event.platform)
        .bind(&event.id)
        .execute(&mut *transaction)
        .await?;
    transaction.commit().await?;
    app.metrics
        .webhook_processed
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(true)
}

/// ID del canal al que pertenece un evento de Kick.
fn broadcaster_id(json: &serde_json::Value) -> Option<u64> {
    json["broadcaster"]["user_id"]
        .as_u64()
        .or_else(|| json["broadcaster_user_id"].as_u64())
}

async fn process(app: &Arc<AppState>, kind: &str, json: &serde_json::Value) {
    let Some(id) = broadcaster_id(json) else {
        return;
    };
    let channel = app
        .user_id_to_key
        .get(&(Platform::Kick, id))
        .and_then(|key| app.channels.get(key.value()).map(|c| c.clone()));
    let Some(ch) = channel else {
        return;
    };
    match kind {
        "chat.message.sent" => {
            let Some(msg) = crate::kick::ingest::chat_message(json, id) else {
                return;
            };
            // El bot escribe como DaiBot: su eco no se muestra ni se procesa, venga de la app o del canal.
            if !crate::kick::sender::is_own_echo(&ch, &msg.text).await {
                chat::receive(app, &ch, &msg).await;
            }
        }
        "channel.followed" => {
            let username = json["follower"]["username"].as_str().unwrap_or("alguien");
            chat::followed(app, &ch, username, kick_role(&json["follower"], id)).await;
        }
        "channel.subscription.new" | "channel.subscription.renewal" => {
            let username = json["subscriber"]["username"].as_str().unwrap_or("alguien");
            let months = json["duration"]
                .as_u64()
                .or_else(|| json["months"].as_u64())
                .unwrap_or(1);
            chat::subscribed(app, &ch, username, months);
        }
        "channel.subscription.gifts" => {
            let username = json["gifter"]["username"].as_str().unwrap_or("alguien");
            let count = json["giftees"].as_array().map_or(0, Vec::len) as u64;
            chat::gifted(app, &ch, username, count);
        }
        "livestream.status.updated" => {
            let live = json["is_live"].as_bool().unwrap_or(false);
            chat::live_status(app, &ch, chat::parse_time(&json["started_at"]), live).await;
        }
        _ => tracing::debug!("[Webhook] Ignorando tipo {kind}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rsa::{
        pkcs1v15::SigningKey,
        signature::{SignatureEncoding, Signer},
        RsaPrivateKey,
    };

    #[test]
    fn signed_body_is_verified_and_tampering_replays_rejected() {
        let private = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
        let key = RsaPublicKey::from(&private);
        let timestamp = "2026-10-03T12:00:00Z";
        let now = chrono::DateTime::parse_from_rfc3339(timestamp)
            .unwrap()
            .timestamp();
        let body = br#"{"content":"hola"}"#;
        let mut message = format!("event.{timestamp}.").into_bytes();
        message.extend_from_slice(body);
        let signature = SigningKey::<Sha256>::new(private).sign(&message);
        let mut headers = HeaderMap::new();
        headers.insert("Kick-Event-Message-Id", "event".parse().unwrap());
        headers.insert("Kick-Event-Message-Timestamp", timestamp.parse().unwrap());
        headers.insert(
            "Kick-Event-Signature",
            STANDARD.encode(signature.to_bytes()).parse().unwrap(),
        );
        assert_eq!(verify(&key, &headers, body, now).unwrap(), "event");
        assert!(verify(&key, &headers, b"altered", now).is_err());
        assert!(verify(&key, &headers, body, now + 301).is_err());
        assert!(verify(&key, &headers, body, now - 301).is_err());
        headers.remove("Kick-Event-Signature");
        assert!(verify(&key, &headers, body, now).is_err());
    }

    #[tokio::test]
    async fn banned_users_only_chat_as_text_while_streamer_keeps_access() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .connect_lazy("postgres://unused:unused@127.0.0.1/unused")
            .unwrap();
        let app = crate::test_support::app(pool);
        let (ch, _rx) = crate::test_support::channel("alpha", 7);
        app.channels.insert("alpha".into(), ch.clone());
        app.user_id_to_key
            .insert((Platform::Kick, 7), "alpha".into());
        ch.banned.write().await.extend([
            "troll".to_string(),
            "badmod".to_string(),
            "alpha".to_string(),
        ]);
        ch.sorteo.lock().await.open = true;
        let message = |name: &str, user_id: u64, badge: &str| {
            serde_json::json!({
                "broadcaster": {"user_id": 7},
                "sender": {"user_id": user_id, "username": name, "identity": {"badges": [{"type": badge}]}},
                "content": "!participar",
            })
        };
        process(&app, "chat.message.sent", &message("Troll", 50, "")).await;
        process(
            &app,
            "chat.message.sent",
            &message("BadMod", 51, "moderator"),
        )
        .await;
        // Si el streamer quedara en la lista por error, su cuenta sigue funcionando.
        process(&app, "chat.message.sent", &message("Alpha", 7, "")).await;
        process(&app, "chat.message.sent", &message("viewer", 52, "")).await;
        assert_eq!(ch.sorteo.lock().await.participants, vec!["Alpha", "viewer"]);
        let user =
            |name: &str, user_id: u64| serde_json::json!({"username": name, "user_id": user_id});
        use crate::platform::is_blocked;
        assert!(!is_blocked(&ch, "SeniorDai", kick_role(&user("SeniorDai", 1), 7)).await);
        assert!(is_blocked(&ch, "@TROLL", kick_role(&user("@TROLL", 1), 7)).await);
        assert!(!is_blocked(&ch, "", kick_role(&serde_json::json!({"user_id": 1}), 7)).await);
    }

    #[test]
    fn kick_key_parses() {
        assert_eq!(rsa::traits::PublicKeyParts::size(&public_key()), 256);
    }
}
