use crate::platform::Platform;
use sqlx::PgPool;

const COLUMNS: &str = "platform, slug, broadcaster_user_id, chatroom_id, access_token, refresh_token, token_expires, panel_token, cmd_discord, cmd_redes, cmd_pc, cmd_horario, follow_goal, queue_state, show_video, playback_token, audio_state";

#[derive(sqlx::FromRow, Clone)]
pub struct ChannelRow {
    /// `Platform::as_str`; la base solo admite valores válidos.
    pub platform: String,
    pub slug: String,
    pub broadcaster_user_id: Option<i64>,
    pub chatroom_id: Option<i64>,
    pub access_token: String,
    pub refresh_token: String,
    pub token_expires: i64,
    pub panel_token: String,
    pub cmd_discord: String,
    pub cmd_redes: String,
    pub cmd_pc: String,
    pub cmd_horario: String,
    pub follow_goal: i64,
    pub queue_state: String,
    pub show_video: bool,
    pub playback_token: String,
    /// JSON de `audio::AudioSettings`.
    pub audio_state: String,
}

pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("./migrations").run(pool).await
}

pub async fn load_all_channels(pool: &PgPool) -> Result<Vec<ChannelRow>, sqlx::Error> {
    sqlx::query_as::<_, ChannelRow>(&format!("SELECT {COLUMNS} FROM channels"))
        .fetch_all(pool)
        .await
}

pub async fn load_channel(
    pool: &PgPool,
    platform: Platform,
    slug: &str,
) -> Result<ChannelRow, sqlx::Error> {
    sqlx::query_as::<_, ChannelRow>(&format!(
        "SELECT {COLUMNS} FROM channels WHERE platform=$1 AND slug=$2"
    ))
    .bind(platform.as_str())
    .bind(slug)
    .fetch_one(pool)
    .await
}

pub async fn upsert_channel(pool: &PgPool, row: &ChannelRow) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO channels
            (slug, broadcaster_user_id, chatroom_id, access_token, refresh_token,
             token_expires, panel_token, cmd_discord, cmd_redes, cmd_pc, cmd_horario, follow_goal, playback_token, platform)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)
         ON CONFLICT (platform, slug) DO UPDATE SET
           broadcaster_user_id = COALESCE(EXCLUDED.broadcaster_user_id, channels.broadcaster_user_id),
           chatroom_id         = COALESCE(EXCLUDED.chatroom_id, channels.chatroom_id),
           access_token        = EXCLUDED.access_token,
           refresh_token       = EXCLUDED.refresh_token,
           token_expires       = EXCLUDED.token_expires,
           playback_token      = CASE WHEN channels.playback_token = '' THEN EXCLUDED.playback_token ELSE channels.playback_token END,
           panel_token         = CASE WHEN channels.panel_token = '' THEN EXCLUDED.panel_token ELSE channels.panel_token END,
           cmd_discord         = CASE WHEN EXCLUDED.cmd_discord  != '' THEN EXCLUDED.cmd_discord  ELSE channels.cmd_discord  END,
           cmd_redes           = CASE WHEN EXCLUDED.cmd_redes    != '' THEN EXCLUDED.cmd_redes    ELSE channels.cmd_redes    END,
           cmd_pc              = CASE WHEN EXCLUDED.cmd_pc       != '' THEN EXCLUDED.cmd_pc       ELSE channels.cmd_pc       END,
           cmd_horario         = CASE WHEN EXCLUDED.cmd_horario  != '' THEN EXCLUDED.cmd_horario  ELSE channels.cmd_horario  END,
           follow_goal         = CASE WHEN EXCLUDED.follow_goal  != 100 THEN EXCLUDED.follow_goal ELSE channels.follow_goal  END",
    )
    .bind(&row.slug)
    .bind(row.broadcaster_user_id)
    .bind(row.chatroom_id)
    .bind(&row.access_token)
    .bind(&row.refresh_token)
    .bind(row.token_expires)
    .bind(&row.panel_token)
    .bind(&row.cmd_discord)
    .bind(&row.cmd_redes)
    .bind(&row.cmd_pc)
    .bind(&row.cmd_horario)
    .bind(row.follow_goal)
    .bind(&row.playback_token)
    .bind(&row.platform)
    .execute(pool)
    .await?;
    Ok(())
}

/// Guarda un texto de comando configurable (!discord, !redes, !pc, !horario).
pub async fn update_command_text(
    pool: &PgPool,
    platform: Platform,
    slug: &str,
    command: &str,
    value: &str,
) -> Result<(), sqlx::Error> {
    let column = match command {
        "discord" => "cmd_discord",
        "redes" => "cmd_redes",
        "pc" => "cmd_pc",
        "horario" => "cmd_horario",
        _ => return Err(sqlx::Error::ColumnNotFound(command.to_string())),
    };
    sqlx::query(&format!(
        "UPDATE channels SET {column}=$1 WHERE platform=$2 AND slug=$3"
    ))
    .bind(value)
    .bind(platform.as_str())
    .bind(slug)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_follow_goal(
    pool: &PgPool,
    platform: Platform,
    slug: &str,
    goal: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE channels SET follow_goal=$1 WHERE platform=$2 AND slug=$3")
        .bind(goal)
        .bind(platform.as_str())
        .bind(slug)
        .execute(pool)
        .await?;
    Ok(())
}

/// Usernames banned on a channel, already normalized to lowercase.
pub async fn load_bans(
    pool: &PgPool,
    platform: Platform,
    slug: &str,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT username FROM chat_bans WHERE platform=$1 AND slug=$2 ORDER BY created_at",
    )
    .bind(platform.as_str())
    .bind(slug)
    .fetch_all(pool)
    .await
}

/// Stores a ban; returns `false` when the user was already banned.
pub async fn add_ban(
    pool: &PgPool,
    platform: Platform,
    slug: &str,
    username: &str,
) -> Result<bool, sqlx::Error> {
    let inserted = sqlx::query(
        "INSERT INTO chat_bans (platform, slug, username, created_at) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
    )
    .bind(platform.as_str())
    .bind(slug)
    .bind(username)
    .bind(unix_now() as i64)
    .execute(pool)
    .await?;
    Ok(inserted.rows_affected() == 1)
}

/// Removes a ban; returns `false` when the user was not banned.
pub async fn remove_ban(
    pool: &PgPool,
    platform: Platform,
    slug: &str,
    username: &str,
) -> Result<bool, sqlx::Error> {
    let deleted =
        sqlx::query("DELETE FROM chat_bans WHERE platform=$1 AND slug=$2 AND username=$3")
            .bind(platform.as_str())
            .bind(slug)
            .bind(username)
            .execute(pool)
            .await?;
    Ok(deleted.rows_affected() == 1)
}

pub async fn update_tokens(
    pool: &PgPool,
    platform: Platform,
    slug: &str,
    access: &str,
    refresh: &str,
    expires: i64,
    previous_refresh: &str,
) -> Result<bool, sqlx::Error> {
    let updated = sqlx::query(
        "UPDATE channels SET access_token=$1, refresh_token=$2, token_expires=$3 WHERE platform=$4 AND slug=$5 AND refresh_token=$6",
    )
    .bind(access)
    .bind(refresh)
    .bind(expires)
    .bind(platform.as_str())
    .bind(slug)
    .bind(previous_refresh)
    .execute(pool)
    .await?;
    Ok(updated.rows_affected() == 1)
}

pub async fn save_oauth_state(
    pool: &PgPool,
    token: &str,
    code_verifier: &str,
) -> Result<(), sqlx::Error> {
    let now = unix_now() as i64;
    sqlx::query(
        "INSERT INTO oauth_state (token, code_verifier, created_at) VALUES ($1,$2,$3)
         ON CONFLICT (token) DO UPDATE SET code_verifier=EXCLUDED.code_verifier, created_at=EXCLUDED.created_at",
    )
    .bind(token)
    .bind(code_verifier)
    .bind(now)
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM oauth_state WHERE created_at < $1")
        .bind(now - 600)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn consume_oauth_state(
    pool: &PgPool,
    token: &str,
) -> Result<Option<String>, sqlx::Error> {
    #[derive(sqlx::FromRow)]
    struct Row {
        code_verifier: String,
        created_at: i64,
    }

    let row = sqlx::query_as::<_, Row>(
        "DELETE FROM oauth_state WHERE token=$1 RETURNING code_verifier, created_at",
    )
    .bind(token)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    if unix_now() as i64 - row.created_at > 600 {
        return Ok(None);
    }
    Ok(Some(row.code_verifier))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Cuenta bot guardada para la plataforma; `None` si todavía no se autorizó.
pub async fn load_bot_account(
    pool: &PgPool,
    platform: Platform,
) -> Result<Option<crate::twitch::bot::BotAccount>, sqlx::Error> {
    let row = sqlx::query_as::<_, (String, String, String, String, i64)>(
        "SELECT user_id, login, access_token, refresh_token, token_expires FROM bot_accounts WHERE platform=$1",
    )
    .bind(platform.as_str())
    .fetch_optional(pool)
    .await?;
    Ok(row.map(
        |(user_id, login, access_token, refresh_token, token_expires)| {
            crate::twitch::bot::BotAccount {
                user_id,
                login,
                access_token,
                refresh_token,
                token_expires,
            }
        },
    ))
}

pub async fn save_bot_account(
    pool: &PgPool,
    platform: Platform,
    bot: &crate::twitch::bot::BotAccount,
    scopes: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO bot_accounts (platform, user_id, login, access_token, refresh_token, token_expires, scopes, updated_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)
         ON CONFLICT (platform) DO UPDATE SET
           user_id=EXCLUDED.user_id, login=EXCLUDED.login, access_token=EXCLUDED.access_token,
           refresh_token=EXCLUDED.refresh_token, token_expires=EXCLUDED.token_expires,
           scopes=EXCLUDED.scopes, updated_at=EXCLUDED.updated_at",
    )
    .bind(platform.as_str())
    .bind(&bot.user_id)
    .bind(&bot.login)
    .bind(&bot.access_token)
    .bind(&bot.refresh_token)
    .bind(bot.token_expires)
    .bind(scopes)
    .bind(unix_now() as i64)
    .execute(pool)
    .await?;
    Ok(())
}

/// Si el broadcaster ya tiene un canal con otro nombre (cambió su login), lo renombra junto
/// con sus baneos y devuelve el nombre anterior. Tokens, ajustes y cola se conservan.
/// Si el nombre nuevo ya tiene su propia fila, no se mezclan: la anterior se queda sin
/// broadcaster y deja de recibir eventos.
pub async fn rename_channel_by_broadcaster(
    pool: &PgPool,
    platform: Platform,
    broadcaster_user_id: i64,
    new_slug: &str,
) -> Result<Option<String>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let old: Option<String> = sqlx::query_scalar(
        "SELECT slug FROM channels WHERE platform=$1 AND broadcaster_user_id=$2 AND slug<>$3 FOR UPDATE",
    )
    .bind(platform.as_str())
    .bind(broadcaster_user_id)
    .bind(new_slug)
    .fetch_optional(&mut *tx)
    .await?;
    let taken: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM channels WHERE platform=$1 AND slug=$2)")
            .bind(platform.as_str())
            .bind(new_slug)
            .fetch_one(&mut *tx)
            .await?;
    if let Some(old) = old.as_ref().filter(|_| taken) {
        sqlx::query("UPDATE channels SET broadcaster_user_id=NULL WHERE platform=$1 AND slug=$2")
            .bind(platform.as_str())
            .bind(old)
            .execute(&mut *tx)
            .await?;
    } else if let Some(old) = &old {
        for table in ["channels", "chat_bans"] {
            sqlx::query(&format!(
                "UPDATE {table} SET slug=$1 WHERE platform=$2 AND slug=$3"
            ))
            .bind(new_slug)
            .bind(platform.as_str())
            .bind(old)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(old)
}
