use super::ApiJson;
use crate::{auth::extract::AdminUser, db::settings, error::ApiError, state::SharedState};
use axum::{extract::State, Json};
use serde::Deserialize;
use serde_json::json;
const KEY: &str = "discord_hook";

#[derive(Deserialize)]
pub struct Hook {
    url: String,
}

fn valid(url: &str) -> bool {
    let Some((id, token)) = url
        .strip_prefix("https://discord.com/api/webhooks/")
        .and_then(|v| v.split_once('/'))
    else {
        return false;
    };
    (15..=22).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_digit())
        && (32..=160).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
}
async fn deliver(url: String, content: String) -> bool {
    if !valid(&url) {
        return false;
    }
    tokio::task::spawn_blocking(move || {
        let body = json!({"content":content,"allowed_mentions":{"parse":[]}}).to_string();
        crate::minecraft::http_agent()
            .post(&url)
            .header("Content-Type", "application/json")
            .send(body.as_bytes())
            .is_ok_and(|r| r.status().is_success())
    })
    .await
    .unwrap_or(false)
}
pub async fn status(
    State(s): State<SharedState>,
    AdminUser(_): AdminUser,
) -> Result<Json<bool>, ApiError> {
    Ok(Json(settings::get(&s.db, KEY).await?.is_some()))
}
pub async fn save(
    State(s): State<SharedState>,
    AdminUser(_): AdminUser,
    ApiJson(req): ApiJson<Hook>,
) -> Result<Json<bool>, ApiError> {
    let enabled = !req.url.is_empty();
    if enabled && !deliver(req.url.clone(), "craftd · Test ✓".into()).await {
        return Err(ApiError::bad_request(
            "discord_failed",
            "invalid webhook or delivery failed",
        ));
    }
    settings::set(&s.db, KEY, enabled.then_some(req.url.as_str())).await?;
    Ok(Json(enabled))
}
pub async fn worker(s: SharedState) {
    let mut last = sqlx::query_scalar::<_, i64>("SELECT coalesce(max(id),0) FROM audit_log")
        .fetch_one(&s.db)
        .await
        .unwrap_or_default();
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        let Ok(rows)=sqlx::query_as::<_,(i64,String,Option<String>)>("SELECT id,action,target_name FROM audit_log WHERE id>? AND action IN ('server.crashed','server.crash_restart','server.backup_failed') ORDER BY id LIMIT 10").bind(last).fetch_all(&s.db).await else{continue};
        if let Some(row) = rows.last() {
            let Ok(hook) = settings::get(&s.db, KEY).await else {
                continue;
            };
            if let Some(url) = hook {
                let text = rows
                    .iter()
                    .map(|(_, a, n)| format!("craftd · {} · {}", n.as_deref().unwrap_or("?"), a))
                    .collect::<Vec<_>>()
                    .join("\n");
                if !deliver(url, text).await {
                    tracing::warn!("Discord notification failed");
                    continue;
                }
            }
            last = row.0;
        }
    }
}
#[test]
fn rejects_external_hosts() {
    assert!(!valid(
        "https://discord.com.example.org/api/webhooks/1/test"
    ));
    assert!(!valid(
        "https://discord.com/api/webhooks/123456789012345678/../../other"
    ));
    assert!(valid(
        "https://discord.com/api/webhooks/123456789012345678/abcdefghijklmnopqrstuvwxyz1234567890"
    ));
}
