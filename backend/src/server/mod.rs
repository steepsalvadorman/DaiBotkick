use crate::{
    audio, commands,
    platform::Platform,
    queue,
    state::{AppState, ChannelState, PlaybackState, PlayerSlot},
    tts,
};
use socketioxide::extract::{Data, SocketRef, TryData};
use std::sync::{atomic::Ordering, Arc};

#[derive(serde::Deserialize)]
struct Auth {
    token: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AdvanceCmd {
    id: String,
    version: u64,
}
#[derive(serde::Deserialize)]
struct PreviousCmd {
    version: u64,
}
#[derive(serde::Deserialize)]
struct PingCmd {
    epoch: Option<u64>,
}
#[derive(serde::Deserialize)]
struct StatusCmd {
    state: PlaybackState,
}
#[derive(serde::Deserialize)]
struct PanelCmd {
    command: String,
    args: Option<String>,
    voice: Option<String>,
    show: Option<bool>,
    index: Option<usize>,
    audio: Option<audio::AudioPatch>,
    token: Option<String>,
}

pub fn authorized(expected: &str, supplied: Option<&str>) -> bool {
    !expected.is_empty() && supplied == Some(expected)
}

pub fn setup(io: &socketioxide::SocketIo, global: Arc<AppState>) {
    io.ns(
        "/",
        move |socket: SocketRef, TryData(auth): TryData<Auth>| {
            let global = global.clone();
            async move {
                let query = socket.req_parts().uri.query().unwrap_or("").to_owned();
                let key = channel_key_from_query(&query);
                let ch = global.channels.get(&key).map(|c| c.clone());
                let Some(ch) = ch else {
                    socket.emit("channelError", "Canal no disponible").ok();
                    return;
                };
                // Los overlays no usan `dockChat`; así no reciben cada mensaje dos veces.
                if !is_overlay(&query) {
                    socket.join(dock_room(&key)).ok();
                }
                socket.join(key).ok();
                let token = auth.ok().and_then(|a| a.token);
                let player_ok = authorized(&ch.playback_token, token.as_deref());
                let socket_id = socket.id.to_string();
                let kick = ch.platform == Platform::Kick;
                if player_ok {
                    let mut player = ch.player.lock().await;
                    if player.is_none() {
                        let epoch = ch.player_epoch.fetch_add(1, Ordering::Relaxed) + 1;
                        *player = Some(PlayerSlot {
                            socket_id: socket_id.clone(),
                            epoch,
                            status: PlaybackState::Idle,
                        });
                        player_status(&global, &ch, PlaybackState::Idle);
                    }
                }
                let slot = ch.player.lock().await;
                let active = slot.as_ref().is_some_and(|p| p.socket_id == socket_id);
                let epoch = slot
                    .as_ref()
                    .filter(|p| p.socket_id == socket_id)
                    .map(|p| p.epoch);
                let status = slot.as_ref().map(|p| p.status).unwrap_or_default();
                if kick {
                    // Con el lock tomado: un cambio simultáneo llega siempre después de esta copia.
                    socket
                        .emit("playerStatus", serde_json::json!({"state":status}))
                        .ok();
                }
                drop(slot);
                // Antes que el rol: el reproductor arranca ya con sus volúmenes guardados.
                if kick {
                    let audio = ch.audio.read().await;
                    socket.emit("audioState", audio.payload()).ok();
                }
                socket
                    .emit(
                        "playbackRole",
                        serde_json::json!({"active":active,"epoch":epoch}),
                    )
                    .ok();
                socket.emit("config", ch.overlay_config().await).ok();
                socket
                    .emit(
                        "stageLights",
                        serde_json::json!({"on":ch.stage_lights.load(Ordering::Relaxed)}),
                    )
                    .ok();
                socket
                    .emit(
                        "toggleVideo",
                        serde_json::json!({"showVideo":ch.show_video.load(Ordering::Relaxed)}),
                    )
                    .ok();
                let q = ch.video_queue.read().await;
                socket.emit("syncQueue", q.sync_payload()).ok();
                drop(q);
                let bingo = ch.bingo.lock().await;
                socket.emit("bingoState", bingo.snapshot()).ok();
                drop(bingo);
                let followers = ch
                    .followers_known
                    .load(Ordering::Relaxed)
                    .then(|| ch.followers.load(Ordering::Relaxed));
                socket
                    .emit("followersUpdate", serde_json::json!({"count":followers}))
                    .ok();
                let (dc, dg) = (ch.clone(), global.clone());
                socket.on_disconnect(
                    move |s: SocketRef, _: socketioxide::socket::DisconnectReason| {
                        let (ch, app) = (dc.clone(), dg.clone());
                        async move {
                            let mut player = ch.player.lock().await;
                            if player
                                .as_ref()
                                .is_some_and(|p| p.socket_id == s.id.to_string())
                            {
                                *player = None;
                                player_status(&app, &ch, PlaybackState::Offline);
                                drop(player);
                                ns_emit(&app, &ch, "playerAvailable", serde_json::json!({}));
                            }
                        }
                    },
                );
                let (ac, ag) = (ch.clone(), global.clone());
                socket.on(
                    "advanceQueue",
                    move |s: SocketRef, Data(data): Data<AdvanceCmd>| {
                        let (ch, app) = (ac.clone(), ag.clone());
                        async move {
                            if ch.cancel.is_cancelled()
                                || !ch
                                    .player
                                    .lock()
                                    .await
                                    .as_ref()
                                    .is_some_and(|p| p.socket_id == s.id.to_string())
                            {
                                return;
                            }
                            match queue::change(&ch, &app, |q| q.advance_if(&data.id, data.version))
                                .await
                            {
                                // El cambio ya se envió a toda la sala, incluido este socket.
                                Ok(true) => return,
                                Ok(false) => {}
                                Err(e) => {
                                    tracing::error!("[Queue][{}] Advance: {e}", ch.slug);
                                    s.emit("operationError", "No se pudo guardar el avance")
                                        .ok();
                                }
                            }
                            let q = ch.video_queue.read().await;
                            s.emit("syncQueue", q.sync_payload()).ok();
                        }
                    },
                );
                let (bc, bg) = (ch.clone(), global.clone());
                socket.on(
                    "previousQueue",
                    move |s: SocketRef, Data(data): Data<PreviousCmd>| {
                        let (ch, app) = (bc.clone(), bg.clone());
                        async move {
                            if ch.cancel.is_cancelled()
                                || !ch
                                    .player
                                    .lock()
                                    .await
                                    .as_ref()
                                    .is_some_and(|p| p.socket_id == s.id.to_string())
                            {
                                return;
                            }
                            match queue::change(&ch, &app, |q| q.previous_if(data.version)).await {
                                Ok(true) => return,
                                Ok(false) => {}
                                Err(e) => {
                                    tracing::error!("[Queue][{}] Previous: {e}", ch.slug);
                                    s.emit(
                                        "operationError",
                                        "No se pudo volver a la canción anterior",
                                    )
                                    .ok();
                                }
                            }
                            let q = ch.video_queue.read().await;
                            s.emit("syncQueue", q.sync_payload()).ok();
                        }
                    },
                );
                // Heartbeat del player: una página desplazada (el slot pasó a otra) se entera
                // acá y corta el audio enseguida, en vez de seguir sonando hasta su propio timeout.
                if player_ok {
                    let hc = ch.clone();
                    socket.on(
                        "playerPing",
                        move |s: SocketRef, Data(data): Data<PingCmd>| {
                            let ch = hc.clone();
                            async move {
                                let slot = ch.player.lock().await;
                                let active = slot.as_ref().is_some_and(|p| {
                                    p.socket_id == s.id.to_string() && Some(p.epoch) == data.epoch
                                });
                                let epoch = slot.as_ref().map(|p| p.epoch);
                                drop(slot);
                                s.emit(
                                    "playerPong",
                                    serde_json::json!({"active":active,"epoch":epoch}),
                                )
                                .ok();
                            }
                        },
                    );
                }
                // El reproductor informa su estado al dock de música y guarda los volúmenes que se
                // cambian desde el propio overlay. Solo cuenta el socket que tiene el slot.
                if player_ok && kick {
                    let (sc, sg) = (ch.clone(), global.clone());
                    socket.on(
                        "playerStatus",
                        move |s: SocketRef, Data(data): Data<StatusCmd>| {
                            let (ch, app) = (sc.clone(), sg.clone());
                            async move {
                                let mut slot = ch.player.lock().await;
                                let Some(player) =
                                    slot.as_mut().filter(|p| p.socket_id == s.id.to_string())
                                else {
                                    return;
                                };
                                if data.state != PlaybackState::Offline
                                    && data.state != player.status
                                {
                                    player.status = data.state;
                                    player_status(&app, &ch, data.state);
                                }
                            }
                        },
                    );
                    let (vc, vg) = (ch.clone(), global.clone());
                    socket.on(
                        "playerAudio",
                        move |s: SocketRef, Data(patch): Data<audio::AudioPatch>| {
                            let (ch, app) = (vc.clone(), vg.clone());
                            async move {
                                let owns_slot = ch
                                    .player
                                    .lock()
                                    .await
                                    .as_ref()
                                    .is_some_and(|p| p.socket_id == s.id.to_string());
                                if ch.cancel.is_cancelled() || !owns_slot {
                                    return;
                                }
                                if let Err(e) = audio::change(&ch, &app, patch).await {
                                    tracing::error!("[Audio][{}] {e}", ch.slug);
                                    s.emit("operationError", "No se pudo guardar el volumen")
                                        .ok();
                                }
                            }
                        },
                    );
                }
                let (pc, pg) = (ch.clone(), global.clone());
                socket.on(
                    "panelCommand",
                    move |s: SocketRef, Data(data): Data<PanelCmd>| {
                        let (ch, app) = (pc.clone(), pg.clone());
                        async move {
                            if ch.cancel.is_cancelled() {
                                return;
                            }
                            if !authorized(&ch.panel_token, data.token.as_deref()) {
                                s.emit(
                                    "operationError",
                                    "Panel no autorizado. Copia de nuevo la URL del dock.",
                                )
                                .ok();
                                return;
                            }
                            let result = match data.command.as_str() {
                                "play" => {
                                    if let Some(url) = data.args {
                                        commands::play(url, "panel".into(), &ch, &app).await;
                                    }
                                    Ok(true)
                                }
                                "tts" => {
                                    if let Some(text) = data.args {
                                        tts::enqueue(
                                            &ch,
                                            &text,
                                            data.voice.as_deref().unwrap_or("dalia"),
                                        );
                                    }
                                    Ok(true)
                                }
                                "skip" => {
                                    queue::change(&ch, &app, |q| {
                                        // Con el ID, un clic justo al terminar la canción no se
                                        // salta también la siguiente.
                                        let current = q.items.first().is_some_and(|head| {
                                            data.args.as_ref().is_none_or(|id| *id == head.id)
                                        });
                                        if current {
                                            q.advance();
                                        }
                                        current
                                    })
                                    .await
                                }
                                "previous" => {
                                    queue::change(&ch, &app, |q| q.previous_if(q.version)).await
                                }
                                "pause" | "resume" if ch.platform == Platform::Kick => {
                                    // Solo obedece el overlay que tiene el slot de reproducción.
                                    ns_emit(
                                        &app,
                                        &ch,
                                        "playerControl",
                                        serde_json::json!({"action":data.command}),
                                    );
                                    Ok(true)
                                }
                                "audio" => {
                                    audio::change(&ch, &app, data.audio.unwrap_or_default()).await
                                }
                                // Por ID: la cola puede haber avanzado mientras el streamer elegía.
                                "removeItem" => {
                                    queue::change(&ch, &app, |q| {
                                        let index = q
                                            .items
                                            .iter()
                                            .position(|item| Some(&item.id) == data.args.as_ref());
                                        if let Some(index) = index {
                                            q.remove(index);
                                        }
                                        index.is_some()
                                    })
                                    .await
                                }
                                "clearQueue" => {
                                    queue::change(&ch, &app, |q| {
                                        q.clear();
                                        true
                                    })
                                    .await
                                }
                                "removeFromQueue" => {
                                    queue::change(&ch, &app, |q| {
                                        let Some(index) = data.index.filter(|i| *i < q.items.len())
                                        else {
                                            return false;
                                        };
                                        q.remove(index);
                                        true
                                    })
                                    .await
                                }
                                "toggleVideo" => {
                                    set_visibility(&ch, &app, data.show.unwrap_or(true))
                                        .await
                                        .map(|_| true)
                                }
                                _ => Ok(false),
                            };
                            if let Err(e) = result {
                                tracing::error!("[Panel][{}] {e}", ch.slug);
                                s.emit("operationError", "No se pudo guardar el cambio")
                                    .ok();
                            }
                        }
                    },
                );
            }
        },
    );
}

pub async fn set_visibility(
    ch: &ChannelState,
    app: &AppState,
    visible: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE channels SET show_video=$1 WHERE platform=$2 AND slug=$3")
        .bind(visible)
        .bind(ch.platform.as_str())
        .bind(&ch.slug)
        .execute(&app.db)
        .await?;
    ch.show_video.store(visible, Ordering::Relaxed);
    ns_emit(
        app,
        ch,
        "toggleVideo",
        serde_json::json!({"showVideo":visible}),
    );
    Ok(())
}

/// Canal pedido por un overlay: `?ch=slug` en Kick o `?tw=login` en Twitch.
fn channel_key_from_query(query: &str) -> String {
    let params: Vec<(String, String)> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    let get = |name: &str| {
        params
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    };
    match get("tw").filter(|login| !login.is_empty()) {
        Some(login) => Platform::Twitch.channel_key(login),
        None => Platform::Kick.channel_key(get("ch").unwrap_or("")),
    }
}

/// Los overlays se identifican con `view=overlay`; un dock (o una página anterior a este
/// parámetro) recibe también el chat completo.
fn is_overlay(query: &str) -> bool {
    url::form_urlencoded::parse(query.as_bytes()).any(|(k, v)| k == "view" && v == "overlay")
}

/// Sala de los docks de un canal. `#` no aparece en slugs ni logins, así que no choca con otra.
fn dock_room(key: &str) -> String {
    format!("{key}#dock")
}

/// Avisa a los docks de un canal de Kick qué hace su reproductor.
fn player_status(global: &AppState, ch: &ChannelState, state: PlaybackState) {
    if ch.platform == Platform::Kick {
        global
            .io
            .to(dock_room(&ch.key()))
            .emit("playerStatus", serde_json::json!({"state":state}))
            .ok();
    }
}

/// Envía un mensaje al chat de los docks del canal.
pub fn dock_emit(global: &AppState, ch: &ChannelState, data: serde_json::Value) {
    global
        .io
        .to(dock_room(&ch.key()))
        .emit("dockChat", data)
        .ok();
}

/// `true` si el canal tiene algún overlay o dock abierto.
pub fn has_viewers(io: &socketioxide::SocketIo, ch: &ChannelState) -> bool {
    io.to(ch.key())
        .sockets()
        .is_ok_and(|sockets| !sockets.is_empty())
}

/// Envía un evento a todos los overlays y docks conectados al canal.
pub fn ns_emit(global: &AppState, ch: &ChannelState, event: &'static str, data: serde_json::Value) {
    global.io.to(ch.key()).emit(event, data).ok();
}

#[cfg(test)]
mod tests {
    #[test]
    fn overlays_pick_their_channel_by_platform() {
        use super::channel_key_from_query as key;
        assert_eq!(key("ch=pepe"), "pepe");
        assert_eq!(key("tw=pepe"), "twitch:pepe");
        assert_eq!(key("tw=pepe&ch=otro"), "twitch:pepe");
        assert_eq!(key("tw=&ch=pepe"), "pepe");
        assert_eq!(
            key("EIO=4&transport=polling&tw=sr_dai_twitch"),
            "twitch:sr_dai_twitch"
        );
        assert_eq!(key(""), "");
    }

    use super::*;
    #[test]
    fn authorization_fails_closed() {
        assert!(!authorized("", None));
        assert!(!authorized("", Some("")));
        assert!(!authorized("secret", Some("wrong")));
        assert!(!authorized("secret", None));
        assert!(authorized("secret", Some("secret")));
    }
}
