//! Audit log view (admin only).

use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::ApiQuery;
use crate::{
    auth::extract::AdminUser,
    db::{self, audit::AuditEntry},
    error::ApiError,
    state::SharedState,
};

pub const DEFAULT_PER_PAGE: u32 = 50;
pub const MAX_PER_PAGE: u32 = 200;

#[derive(Debug, Deserialize)]
pub struct PageQuery {
    /// 1-based page number.
    page: Option<u32>,
    per_page: Option<u32>,
}

#[derive(Debug, Serialize, TS)]
#[ts(export)]
pub struct AuditPage {
    /// Newest first.
    pub entries: Vec<AuditEntry>,
    pub page: u32,
    pub per_page: u32,
    pub total: i64,
}

pub async fn list(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
    ApiQuery(q): ApiQuery<PageQuery>,
) -> Result<Json<AuditPage>, ApiError> {
    let page = q.page.unwrap_or(1).max(1);
    let per_page = q
        .per_page
        .unwrap_or(DEFAULT_PER_PAGE)
        .clamp(1, MAX_PER_PAGE);
    let offset = i64::from(page - 1) * i64::from(per_page);
    let (entries, total) = db::audit::page(&state.db, i64::from(per_page), offset).await?;
    Ok(Json(AuditPage {
        entries,
        page,
        per_page,
        total,
    }))
}
