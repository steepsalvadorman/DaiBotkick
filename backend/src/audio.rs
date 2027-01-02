//! Volumen de la música y de las voces del overlay de Kick. Se guarda por canal, así que
//! sobrevive a las recargas de la fuente de OBS; lo cambian el dock de música y el propio overlay.
use crate::{
    platform::Platform,
    state::{AppState, ChannelState},
};
use serde::{Deserialize, Serialize};

const VOLUME_MAX: u8 = 100;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AudioSettings {
    pub music: u8,
    pub voice: u8,
    pub music_muted: bool,
    pub voice_muted: bool,
    /// Bajar la música mientras suena una voz o una alerta.
    pub duck: bool,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            music: 85,
            voice: 100,
            music_muted: false,
            voice_muted: false,
            duck: true,
        }
    }
}

/// Cambio parcial: solo se tocan los campos presentes.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AudioPatch {
    pub music: Option<u8>,
    pub voice: Option<u8>,
    pub music_muted: Option<bool>,
    pub voice_muted: Option<bool>,
    pub duck: Option<bool>,
}

impl AudioSettings {
    /// Lee lo guardado en la base; un valor ilegible vuelve a los volúmenes por defecto.
    pub fn from_db(raw: &str) -> Self {
        let saved: Self = serde_json::from_str(raw).unwrap_or_default();
        Self {
            music: saved.music.min(VOLUME_MAX),
            voice: saved.voice.min(VOLUME_MAX),
            ..saved
        }
    }

    fn with(&self, patch: &AudioPatch) -> Self {
        Self {
            music: patch.music.unwrap_or(self.music).min(VOLUME_MAX),
            voice: patch.voice.unwrap_or(self.voice).min(VOLUME_MAX),
            music_muted: patch.music_muted.unwrap_or(self.music_muted),
            voice_muted: patch.voice_muted.unwrap_or(self.voice_muted),
            duck: patch.duck.unwrap_or(self.duck),
        }
    }

    pub fn payload(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("serializable audio settings")
    }
}

/// Guarda el cambio antes de mostrarlo y lo emite con el lock tomado, para que los overlays y
/// docks lo reciban en orden. `false` si no cambió nada o si el canal no es de Kick.
pub async fn change(
    ch: &ChannelState,
    app: &AppState,
    patch: AudioPatch,
) -> Result<bool, sqlx::Error> {
    if ch.platform != Platform::Kick {
        return Ok(false);
    }
    let mut current = ch.audio.write().await;
    let next = current.with(&patch);
    if next == *current {
        return Ok(false);
    }
    sqlx::query("UPDATE channels SET audio_state=$1 WHERE platform=$2 AND slug=$3")
        .bind(next.payload().to_string())
        .bind(ch.platform.as_str())
        .bind(&ch.slug)
        .execute(&app.db)
        .await?;
    *current = next;
    crate::server::ns_emit(app, ch, "audioState", current.payload());
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings_fill_gaps_and_stay_in_range() {
        assert_eq!(AudioSettings::from_db("{}"), AudioSettings::default());
        assert_eq!(AudioSettings::from_db("roto"), AudioSettings::default());
        let saved = AudioSettings::from_db(r#"{"music":250,"voiceMuted":true}"#);
        assert_eq!((saved.music, saved.voice), (100, 100));
        assert!(saved.voice_muted && saved.duck && !saved.music_muted);
        let text = saved.payload().to_string();
        assert_eq!(AudioSettings::from_db(&text), saved);
    }

    #[test]
    fn a_patch_only_touches_its_fields() {
        let patch: AudioPatch = serde_json::from_str(r#"{"music":30,"musicMuted":true}"#).unwrap();
        let next = AudioSettings::default().with(&patch);
        assert_eq!((next.music, next.voice), (30, 100));
        assert!(next.music_muted && !next.voice_muted && next.duck);
        assert!(serde_json::from_str::<AudioPatch>(r#"{"music":-1}"#).is_err());
    }
}
