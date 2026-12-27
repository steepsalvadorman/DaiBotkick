use crate::state::{AppState, ChannelState};
use std::sync::{atomic::Ordering, Arc};

/// Sin overlays ni docks abiertos, o para datos que cambian poco, se consulta 1 de cada 5 minutos.
pub const SLOW_EVERY: u64 = 5;

pub fn start_channel(io: socketioxide::SocketIo, ch: Arc<ChannelState>, global: Arc<AppState>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
        let mut minute = 0u64;
        loop {
            tokio::select! { _ = ch.cancel.cancelled() => return, _ = ticker.tick() => {} }
            let slow = minute.is_multiple_of(SLOW_EVERY);
            minute += 1;
            if !slow && !crate::server::has_viewers(&io, &ch) {
                continue;
            }
            tokio::select! { _ = ch.cancel.cancelled() => return, _ = fetch(&global, &ch, &io, slow) => {} }
        }
    });
}
/// Pide a Kick el nombre original del streamer (con mayúsculas y `_`) y su foto de perfil una sola vez.
async fn display_name(global: &AppState, ch: &ChannelState, io: &socketioxide::SocketIo) {
    if !ch.display_name.read().await.is_empty() {
        return;
    }
    let token = ch.access_token.read().await.clone();
    let Ok(response) = global
        .http
        .get(format!("{}/users", global.kick_endpoints.api))
        .bearer_auth(token)
        .send()
        .await
    else {
        return;
    };
    if !response.status().is_success() {
        tracing::warn!(
            "[Stats][{}] Nombre de canal: HTTP {}",
            ch.slug,
            response.status()
        );
        return;
    }
    let Ok(data) = response.json::<serde_json::Value>().await else {
        return;
    };
    let Some(user) = data["data"].as_array().and_then(|users| users.first()) else {
        return;
    };
    // El nombre debe coincidir con el slug: así el avatar es del streamer del canal y no de otra cuenta.
    let Some(name) = user["name"]
        .as_str()
        .map(str::trim)
        .filter(|name| crate::state::display_name_matches(name, &ch.slug))
    else {
        return;
    };
    if let Some(avatar) = user["profile_picture"]
        .as_str()
        .map(str::trim)
        .filter(|url| crate::state::avatar_url_valid(url))
    {
        *ch.avatar_url.write().await = avatar.to_owned();
    }
    *ch.display_name.write().await = name.to_owned();
    io.to(ch.key())
        .emit("config", ch.overlay_config().await)
        .ok();
}

/// Estado del directo y, si `with_followers`, el total de seguidores.
async fn fetch(
    global: &AppState,
    ch: &ChannelState,
    io: &socketioxide::SocketIo,
    with_followers: bool,
) {
    let Some(id) = *ch.channel_id.read().await else {
        return;
    };
    display_name(global, ch, io).await;
    let token = ch.access_token.read().await.clone();
    let Ok(response) = global
        .http
        .get(format!("{}/channels", global.kick_endpoints.api))
        .query(&[("broadcaster_user_id", id.to_string())])
        .bearer_auth(token)
        .send()
        .await
    else {
        return;
    };
    if !response.status().is_success() {
        tracing::warn!("[Stats][{}] HTTP {}", ch.slug, response.status());
        return;
    }
    let Ok(data) = response.json::<serde_json::Value>().await else {
        return;
    };
    let Some(channel) = data["data"].as_array().and_then(|a| a.first()) else {
        return;
    };
    let stream = &channel["stream"];
    let live = stream["is_live"].as_bool().unwrap_or(false);
    let started = if live {
        stream["start_time"]
            .as_str()
            .or_else(|| stream["started_at"].as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|t| t.with_timezone(&chrono::Utc))
    } else {
        None
    };
    *ch.live_since.write().await = started;
    let mut followers = channel["followers_count"]
        .as_u64()
        .or_else(|| channel["follower_count"].as_u64());
    if followers.is_none() {
        if !with_followers {
            return;
        }
        // La API pública oficial no incluye seguidores; la web de Kick sí.
        followers = legacy_followers(global, &ch.slug).await;
    }
    if let Some(count) = followers {
        ch.followers.store(count, Ordering::Relaxed);
    }
    ch.followers_known
        .store(followers.is_some(), Ordering::Relaxed);
}

async fn legacy_followers(global: &AppState, slug: &str) -> Option<u64> {
    let response = global
        .http
        .get(format!("https://kick.com/api/v2/channels/{slug}"))
        .header(
            reqwest::header::USER_AGENT,
            "Mozilla/5.0 (compatible; DaiBot)",
        )
        .header(reqwest::header::ACCEPT, "application/json")
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        tracing::debug!(
            "[Stats][{slug}] seguidores (web) HTTP {}",
            response.status()
        );
        return None;
    }
    let json: serde_json::Value = response.json().await.ok()?;
    json["followers_count"]
        .as_u64()
        .or_else(|| json["followersCount"].as_u64())
}
