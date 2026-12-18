//! WebAuthn ceremonies are bound to a session, consumed once and valid for 3 minutes.
use super::{
    account,
    auth::{complete, LoginResponse},
    ApiJson, ApiPath, ClientIp,
};
use crate::{
    auth::{
        self,
        backend::{AuthSession, SessionUser},
        extract::CurrentUser,
    },
    db,
    error::ApiError,
    state::SharedState,
};
use axum::{extract::State, http::StatusCode, Json};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use tower_sessions::Session;
use webauthn_rs::prelude::*;

fn invalid() -> ApiError {
    ApiError::bad_request("passkey_failed", "passkey unavailable or rejected")
}
fn web(state: &SharedState) -> Result<Webauthn, ApiError> {
    let url =
        Url::parse(state.public_origin.as_deref().ok_or_else(invalid)?).map_err(|_| invalid())?;
    let host = url.domain().ok_or_else(invalid)?;
    if url.scheme() != "https" && host != "localhost" {
        return Err(invalid());
    }
    WebauthnBuilder::new(host, &url)
        .map_err(|_| invalid())?
        .rp_name("craftd")
        .build()
        .map_err(|_| invalid())
}

async fn remember(
    state: &SharedState,
    session: &Session,
    uid: i64,
    key: &str,
    data: impl Serialize,
) -> Result<(), ApiError> {
    let nonce = auth::random_hex(32)?;
    let now = db::now();
    sqlx::query("DELETE FROM ceremonies WHERE expires<=?")
        .bind(now)
        .execute(&state.db)
        .await?;
    sqlx::query("INSERT INTO ceremonies VALUES(?,?,?,?)")
        .bind(&nonce)
        .bind(uid)
        .bind(serde_json::to_string(&data).map_err(|_| invalid())?)
        .bind(now + 180)
        .execute(&state.db)
        .await?;
    session.insert(key, nonce).await?;
    Ok(())
}
async fn take<T: DeserializeOwned>(
    state: &SharedState,
    session: &Session,
    key: &str,
) -> Result<(i64, T), ApiError> {
    let nonce = session.remove::<String>(key).await?.ok_or_else(invalid)?;
    let (uid, payload) = sqlx::query_as::<_, (i64, String)>(
        "DELETE FROM ceremonies WHERE nonce=? AND expires>? RETURNING user_id,payload",
    )
    .bind(nonce)
    .bind(db::now())
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(invalid)?;
    Ok((uid, serde_json::from_str(&payload).map_err(|_| invalid())?))
}
async fn keys(state: &SharedState, uid: i64) -> Result<Vec<Passkey>, ApiError> {
    sqlx::query_scalar::<_, String>("SELECT payload FROM passkeys WHERE user_id=?")
        .bind(uid)
        .fetch_all(&state.db)
        .await?
        .iter()
        .map(|p| serde_json::from_str(p).map_err(|_| invalid()))
        .collect()
}
pub async fn list(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
) -> Result<Json<Value>, ApiError> {
    let entries =
        sqlx::query_as::<_, (i64, i64)>("SELECT id,created FROM passkeys WHERE user_id=?")
            .bind(user.id)
            .fetch_all(&state.db)
            .await?;
    Ok(Json(
        json!({"available":web(&state).is_ok(),"keys":entries}),
    ))
}
pub async fn remove(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ApiPath(id): ApiPath<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM passkeys WHERE user_id=? AND id=?")
        .bind(user.id)
        .bind(id)
        .execute(&state.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn register(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    ClientIp(ip): ClientIp,
    session: Session,
    ApiJson(body): ApiJson<account::TotpSetupRequest>,
) -> Result<Json<Value>, ApiError> {
    let web = web(&state)?;
    let key = user.username.to_ascii_lowercase();
    account::throttle(&state, ip, &key)?;
    if let Err(e) = account::check_password(&state, &user, body.password).await {
        state.limiter.record_failure(&key);
        return Err(e);
    }
    let existing = keys(&state, user.id).await?;
    if existing.len() >= 10 {
        return Err(invalid());
    }
    let exclude = existing.iter().map(|k| k.cred_id().clone()).collect();
    let (options, pending) = web
        .start_passkey_registration(
            Uuid::from_u128(user.id as u128),
            &user.username,
            &user.username,
            Some(exclude),
        )
        .map_err(|_| invalid())?;
    remember(&state, &session, user.id, "register", pending).await?;
    Ok(Json(json!(options)))
}

pub async fn save(
    State(state): State<SharedState>,
    CurrentUser(user): CurrentUser,
    session: Session,
    ApiJson(response): ApiJson<RegisterPublicKeyCredential>,
) -> Result<StatusCode, ApiError> {
    let (uid, pending) = take::<PasskeyRegistration>(&state, &session, "register").await?;
    if uid != user.id {
        return Err(invalid());
    }
    let passkey = web(&state)?
        .finish_passkey_registration(&response, &pending)
        .map_err(|_| invalid())?;
    let result=sqlx::query("INSERT OR IGNORE INTO passkeys(user_id,credential,payload,created) SELECT ?,?,?,? WHERE (SELECT count(*) FROM passkeys WHERE user_id=?)<10")
        .bind(uid).bind(auth::hex(passkey.cred_id().as_ref())).bind(json!(passkey).to_string()).bind(db::now()).bind(uid).execute(&state.db).await?;
    if result.rows_affected() != 1 {
        return Err(invalid());
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Start {
    username: String,
}

pub async fn start(
    State(state): State<SharedState>,
    ClientIp(ip): ClientIp,
    session: Session,
    ApiJson(req): ApiJson<Start>,
) -> Result<Json<Value>, ApiError> {
    let name = req.username.trim();
    auth::validate_username(name)?;
    account::throttle(&state, ip, &name.to_ascii_lowercase())?;
    let user = db::users::find_public_by_username(&state.db, name)
        .await?
        .ok_or_else(invalid)?;
    let keys = keys(&state, user.id).await?;
    if keys.is_empty() {
        return Err(invalid());
    }
    let (options, pending) = web(&state)?
        .start_passkey_authentication(&keys)
        .map_err(|_| invalid())?;
    remember(&state, &session, user.id, "authenticate", pending).await?;
    Ok(Json(json!(options)))
}

pub async fn finish(
    State(state): State<SharedState>,
    ClientIp(ip): ClientIp,
    auth_session: AuthSession,
    session: Session,
    ApiJson(response): ApiJson<PublicKeyCredential>,
) -> Result<Json<LoginResponse>, ApiError> {
    let (uid, pending) = take::<PasskeyAuthentication>(&state, &session, "authenticate").await?;
    let found = db::users::find_by_id(&state.db, uid)
        .await?
        .ok_or_else(invalid)?;
    let name = found.user.username.to_ascii_lowercase();
    account::throttle(&state, ip, &name)?;
    let result = web(&state)?
        .finish_passkey_authentication(&response, &pending)
        .map_err(|_| {
            state.limiter.record_failure(&name);
            invalid()
        })?;
    if !result.user_verified() {
        return Err(invalid());
    }
    let cred = auth::hex(result.cred_id().as_ref());
    let previous = sqlx::query_scalar::<_, String>(
        "SELECT payload FROM passkeys WHERE user_id=? AND credential=?",
    )
    .bind(uid)
    .bind(&cred)
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(invalid)?;
    let mut passkey: Passkey = serde_json::from_str(&previous).map_err(|_| invalid())?;
    passkey.update_credential(&result).ok_or_else(invalid)?;
    let updated =
        sqlx::query("UPDATE passkeys SET payload=? WHERE user_id=? AND credential=? AND payload=?")
            .bind(json!(passkey).to_string())
            .bind(uid)
            .bind(cred)
            .bind(previous)
            .execute(&state.db)
            .await?;
    if updated.rows_affected() != 1 {
        return Err(invalid());
    }
    complete(
        state,
        ip,
        auth_session,
        session,
        SessionUser::new(found.user, &found.password_hash),
    )
    .await
}
