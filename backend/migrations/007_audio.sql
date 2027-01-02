-- Volúmenes de música y voces del overlay de Kick, elegidos desde el dock de música.
-- JSON de `audio::AudioSettings`; los campos que falten toman su valor por defecto.
ALTER TABLE channels ADD COLUMN IF NOT EXISTS audio_state TEXT NOT NULL DEFAULT '{}';
