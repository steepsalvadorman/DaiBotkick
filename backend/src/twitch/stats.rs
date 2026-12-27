//! Seguidores y estado del directo de un canal de Twitch para `!seguidores` y `!uptime` (que
//! también se actualiza al instante por EventSub): cada 60 s con un overlay o dock abierto,
//! cada 5 minutos si no hay ninguno.

use crate::{
    server::has_viewers,
    state::{AppState, ChannelState},
    stats::SLOW_EVERY,
};
use std::sync::{atomic::Ordering, Arc};

pub async fn run(ch: Arc<ChannelState>, app: Arc<AppState>) {
    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
    let mut minute = 0u64;
    loop {
        ticker.tick().await;
        let slow = minute.is_multiple_of(SLOW_EVERY);
        minute += 1;
        if !slow && !has_viewers(&app.io, &ch) {
            continue;
        }
        let Some(id) = *ch.channel_id.read().await else {
            continue;
        };
        refresh(&ch, &app, id).await;
    }
}

pub(crate) async fn refresh(ch: &Arc<ChannelState>, app: &Arc<AppState>, id: u64) {
    let stream = super::helix(ch, app, |http, api| {
        http.get(format!("{api}/streams"))
            .query(&[("user_id", id.to_string())])
    })
    .await;
    if let Ok(json) = read(stream).await {
        *ch.live_since.write().await = live_since(&json["data"][0]);
    }
    let followers = super::helix(ch, app, |http, api| {
        http.get(format!("{api}/channels/followers"))
            .query(&[("broadcaster_id", id.to_string()), ("first", "1".into())])
    })
    .await;
    let total = read(followers).await.ok().and_then(|j| j["total"].as_u64());
    if let Some(count) = total {
        ch.followers.store(count, Ordering::Relaxed);
    }
    ch.followers_known.store(total.is_some(), Ordering::Relaxed);
}

async fn read(
    response: Result<reqwest::Response, super::HelixError>,
) -> Result<serde_json::Value, ()> {
    response.map_err(|_| ())?.json().await.map_err(|_| ())
}

/// Inicio del directo. `GET /helix/streams` solo devuelve el directo si está en vivo.
fn live_since(stream: &serde_json::Value) -> Option<chrono::DateTime<chrono::Utc>> {
    crate::chat::parse_time(&stream["started_at"]).filter(|_| stream["type"] == "live")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn offline_channels_have_no_start_time() {
        let started = live_since(&json!({"type": "live", "started_at": "2026-11-15T18:00:00Z"}));
        assert_eq!(started.unwrap().to_rfc3339(), "2026-11-15T18:00:00+00:00");
        assert_eq!(
            live_since(&json!({"type": "", "started_at": "2026-11-15T18:00:00Z"})),
            None
        );
        assert_eq!(live_since(&serde_json::Value::Null), None);
    }
}
