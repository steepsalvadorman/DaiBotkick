use crate::{cooldown::CooldownManager, queue::VideoQueue, tts};
use dashmap::DashMap;
use std::sync::{atomic::AtomicU64, Arc};
use tokio::sync::{mpsc, Mutex, RwLock, Semaphore};
use tokio_util::sync::CancellationToken;

pub struct SorteoState {
    pub open: bool,
    pub participants: Vec<String>,
}

pub struct ChannelCommands {
    pub discord: String,
    pub redes: String,
    pub pc: String,
    pub horario: String,
}

pub struct GlobalConfig {
    pub client_id: String,
    pub client_secret: String,
    pub port: u16,
    pub overlay_dir: String,
    pub base_url: String,
    pub tts_cache_dir: String,
    pub fish_audio_api_key: String,
    /// `None` si faltan las variables `TWITCH_*`: Twitch queda desactivado.
    pub twitch: Option<crate::twitch::Config>,
}

/// Slot de reproducción: qué socket suena y con qué generación.
/// La epoch crece en cada asignación; un cliente desplazado la consulta con
/// `playerPing` para dejar de sonar apenas descubre que perdió el slot
/// (evita el audio doble durante el relevo entre dos páginas del overlay).
pub struct PlayerSlot {
    pub socket_id: String,
    pub epoch: u64,
    /// Lo último que informó el reproductor, para los docks que se abren después.
    pub status: PlaybackState,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackState {
    /// Ningún overlay tiene el slot de reproducción.
    #[default]
    Offline,
    /// Overlay conectado, sin canción cargada.
    Idle,
    Loading,
    Playing,
    Paused,
}

/// Estado de un canal específico (un streamer).
pub struct ChannelState {
    pub slug: String,
    /// Plataforma del canal: de ella salen sus eventos y a ella van sus respuestas.
    pub platform: crate::platform::Platform,
    pub access_token: Arc<RwLock<String>>,
    pub refresh_token_val: Arc<RwLock<String>>,
    /// Last DB value, retained across failed writes to recover rotated tokens safely.
    pub persisted_refresh_token: RwLock<String>,
    pub channel_id: Arc<RwLock<Option<u64>>>,
    pub followers: Arc<AtomicU64>,
    pub followers_known: std::sync::atomic::AtomicBool,
    pub follow_goal: AtomicU64,
    pub video_queue: Arc<RwLock<VideoQueue>>,
    pub tts_tx: mpsc::Sender<tts::TtsQueueItem>,
    pub sorteo: Arc<Mutex<SorteoState>>,
    pub bingo: Mutex<crate::bingo::Bingo>,
    pub cooldown: Arc<Mutex<CooldownManager>>,
    /// Textos de !discord, !redes, !pc y !horario; el streamer los cambia con !set.
    pub commands: RwLock<ChannelCommands>,
    pub panel_token: String,
    pub playback_token: String,
    pub cancel: CancellationToken,
    pub refresh_lock: Mutex<()>,
    /// Una búsqueda de canción a la vez por canal, en orden de llegada.
    pub search_lock: Mutex<()>,
    pub token_expires: AtomicU64,
    pub player: Mutex<Option<PlayerSlot>>,
    /// Contador monótono de asignaciones del slot; nunca se reinicia aunque el slot quede libre.
    pub player_epoch: AtomicU64,
    pub show_video: std::sync::atomic::AtomicBool,
    /// Volúmenes del overlay; solo se usan en los canales de Kick.
    pub audio: RwLock<crate::audio::AudioSettings>,
    pub live_since: RwLock<Option<chrono::DateTime<chrono::Utc>>>,
    /// Último envío del bot al chat de Twitch, para espaciar los mensajes; Kick no lo usa.
    pub last_chat_send: Mutex<Option<std::time::Instant>>,
    /// Últimos mensajes que envió el bot; su eco en el webhook no se muestra en el overlay.
    pub recent_sent: Mutex<std::collections::VecDeque<String>>,
    /// Nombre de usuario tal como lo escribió el streamer en Kick (p. ej. `Frank_Arr`);
    /// vacío hasta consultarlo. El slug (`frank-arr`) solo sirve para URLs.
    pub display_name: RwLock<String>,
    /// Foto de perfil del streamer en Kick (URL https); vacía hasta consultarla.
    pub avatar_url: RwLock<String>,
    /// Usuarios baneados con !ban (en minúsculas): su chat se muestra como texto y nada más.
    pub banned: RwLock<std::collections::HashSet<String>>,
    /// Luces de fiesta sobre todo el overlay, activadas por el streamer con !disco.
    pub stage_lights: std::sync::atomic::AtomicBool,
}

impl ChannelState {
    /// Clave del canal en `AppState::channels` y sala de Socket.IO de sus overlays.
    pub fn key(&self) -> String {
        self.platform.channel_key(&self.slug)
    }

    /// `username` debe venir ya normalizado con `normalize_username`.
    pub async fn is_banned(&self, username: &str) -> bool {
        self.banned.read().await.contains(username)
    }

    /// Datos del canal para el overlay: nombre original si se conoce, si no el slug.
    pub async fn overlay_config(&self) -> serde_json::Value {
        let name = self.display_name.read().await.clone();
        let name = if name.is_empty() {
            self.slug.clone()
        } else {
            name
        };
        let avatar = self.avatar_url.read().await.clone();
        let channel_url = match self.platform {
            crate::platform::Platform::Kick => format!("kick.com/{}", self.slug),
            crate::platform::Platform::Twitch => format!("twitch.tv/{}", self.slug),
        };
        // `kick_url` se mantiene para overlays abiertos con una versión anterior de app.js.
        let mut config = serde_json::json!({
            "channel_name": name,
            "channel_url": channel_url,
            "kick_url": channel_url,
        });
        if !avatar.is_empty() {
            config["avatar_url"] = avatar.into();
        }
        config
    }
}

/// Acepta el nombre de Kick solo si corresponde al slug del canal: Kick genera el slug
/// en minúsculas y cambiando `_` por `-`, así que el nombre conserva ambos tal cual.
pub fn avatar_url_valid(url: &str) -> bool {
    url.len() <= 500
        && url.strip_prefix("https://").is_some_and(|rest| {
            !rest.is_empty()
                && !rest
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
        })
}

/// Nombre de usuario de Kick comparable: sin `@`, sin espacios y en minúsculas.
/// Devuelve `None` si no es un nombre válido de Kick.
pub fn normalize_username(raw: &str) -> Option<String> {
    let name = raw.trim().trim_start_matches('@');
    (!name.is_empty()
        && name.len() <= 25
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
    .then(|| name.to_ascii_lowercase())
}

pub fn display_name_matches(name: &str, slug: &str) -> bool {
    !name.is_empty()
        && name.len() <= 100
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && name.to_ascii_lowercase().replace('_', "-")
            == slug.to_ascii_lowercase().replace('_', "-")
}

#[cfg(test)]
mod tests {
    use super::{avatar_url_valid, display_name_matches, normalize_username};

    #[test]
    fn usernames_normalize_for_bans() {
        assert_eq!(
            normalize_username(" @Troll_99 ").as_deref(),
            Some("troll_99")
        );
        assert_eq!(
            normalize_username("Some-User").as_deref(),
            Some("some-user")
        );
        assert_eq!(normalize_username(""), None);
        assert_eq!(normalize_username("@"), None);
        assert_eq!(normalize_username("dos palabras"), None);
        assert_eq!(normalize_username("<script>"), None);
        assert_eq!(normalize_username(&"a".repeat(26)), None);
    }

    #[test]
    fn avatar_url_only_accepts_plain_https_urls() {
        assert!(avatar_url_valid(
            "https://files.kick.com/images/user/1/profile_image/a.webp"
        ));
        assert!(!avatar_url_valid("http://files.kick.com/a.webp"));
        assert!(!avatar_url_valid("https://"));
        assert!(!avatar_url_valid("https://x.com/a\" onerror=\"x"));
        assert!(!avatar_url_valid("javascript:alert(1)"));
        assert!(!avatar_url_valid(""));
    }

    #[test]
    fn display_name_keeps_underscores_and_case_only_for_the_same_channel() {
        assert!(display_name_matches("Frank_Arr", "frank-arr"));
        assert!(display_name_matches("Frank_Arr", "frank_arr"));
        assert!(display_name_matches("Senior-Dai", "senior-dai"));
        assert!(display_name_matches("SeniorDai", "seniordai"));
        assert!(!display_name_matches("OtroCanal", "frank-arr"));
        assert!(!display_name_matches("Frank_Arr2", "frank-arr"));
        assert!(!display_name_matches("<b>Frank_Arr</b>", "frank-arr"));
        assert!(!display_name_matches("", "frank-arr"));
    }
}

/// Estado global del servidor (compartido entre todos los canales).
pub struct AppState {
    pub config: GlobalConfig,
    pub http: reqwest::Client,
    pub kick_endpoints: crate::kick::Endpoints,
    pub twitch_endpoints: crate::twitch::Endpoints,
    /// Cuenta DaiBotsito; `None` hasta autorizarla en `/auth/twitch/bot`.
    pub twitch_bot: RwLock<Option<crate::twitch::bot::BotAccount>>,
    /// Token de app de Twitch para EventSub y su vencimiento (unix).
    pub twitch_app_token: Mutex<Option<(String, i64)>>,
    pub io: socketioxide::SocketIo,
    pub db: sqlx::PgPool,
    /// Clave del canal (`Platform::channel_key`) → ChannelState
    pub channels: Arc<DashMap<String, Arc<ChannelState>>>,
    /// (plataforma, ID del broadcaster) → clave del canal (para rutear webhooks)
    pub user_id_to_key: Arc<DashMap<(crate::platform::Platform, u64), String>>,
    pub channel_lock: Mutex<()>,
    pub shutdown: CancellationToken,
    pub tts_slots: Arc<Semaphore>,
    pub search_slots: Semaphore,
    pub webhook_key: rsa::RsaPublicKey,
    /// Avisa al worker de que hay eventos nuevos, para no consultar la base sin motivo.
    pub inbox: tokio::sync::Notify,
    pub metrics: Arc<Metrics>,
    pub bingo_auth: crate::bingo_auth::ViewerAuth,
}

#[derive(Default)]
pub struct Metrics {
    pub webhook_rejected: AtomicU64,
    pub webhook_received: AtomicU64,
    pub webhook_duplicates: AtomicU64,
    pub webhook_processed: AtomicU64,
}
