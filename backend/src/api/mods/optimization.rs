use super::*;
use crate::{auth::extract::AdminUser, db::servers::ServerType};

#[derive(Deserialize)]
pub struct Query {
    #[serde(rename = "type")]
    server_type: ServerType,
    version: String,
}

#[derive(Serialize, TS)]
#[ts(export)]
pub struct OptimizationOptions {
    pub game_version: String,
    pub chunky: Option<String>,
    pub spark: Option<String>,
    pub spark_bundled: bool,
    pub lithium: Option<String>,
    pub ferrite_core: Option<String>,
}

fn bundled_spark(server: ServerType, version: &str) -> bool {
    if server != ServerType::Paper {
        return false;
    }
    let mut numbers = version.split(['.', '-']);
    let major = numbers.next().and_then(|v| v.parse::<u32>().ok());
    let minor = numbers.next().and_then(|v| v.parse::<u32>().ok());
    major.is_some_and(|v| v > 1) || (major == Some(1) && minor.is_some_and(|v| v >= 21))
}

async fn candidate(
    state: &SharedState,
    loader: Loader,
    game_version: &str,
    slug: &str,
) -> Result<Option<String>, ApiError> {
    let project = mod_project(state, slug).await?;
    let versions = state
        .modrinth
        .project_versions(&project.id, loader.loaders(), Some(game_version), false)
        .await?;
    let versions = versions
        .iter()
        .filter(|v| {
            v.project_id == project.id
                && v.loaders
                    .iter()
                    .any(|name| loader.loaders().contains(&name.as_str()))
                && v.game_versions
                    .iter()
                    .any(|version| version == game_version)
        })
        .cloned()
        .collect::<Vec<_>>();
    Ok(pick_version(&versions).map(|v| v.id.clone()))
}

pub async fn options(
    State(state): State<SharedState>,
    AdminUser(_): AdminUser,
    ApiQuery(query): ApiQuery<Query>,
) -> Result<Json<OptimizationOptions>, ApiError> {
    let version = super::super::servers::validate_version(&query.version)?;
    let game_version = if version == "LATEST" || version == "SNAPSHOT" {
        let manifest = state.versions.get().await.map_err(|_| {
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "minecraft_versions_unavailable",
                "cannot resolve Minecraft version",
            )
        })?;
        if version == "LATEST" {
            manifest.latest_release.clone()
        } else {
            manifest.latest_snapshot.clone()
        }
    } else {
        version
    };
    let spark_bundled = bundled_spark(query.server_type, &game_version);
    let (chunky, spark, lithium, ferrite_core) =
        if let Some(loader) = Loader::for_server(query.server_type) {
            tokio::try_join!(
                candidate(&state, loader, &game_version, "chunky"),
                async {
                    if spark_bundled {
                        Ok(None)
                    } else {
                        candidate(&state, loader, &game_version, "spark").await
                    }
                },
                async {
                    if loader == Loader::Paper {
                        Ok(None)
                    } else {
                        candidate(&state, loader, &game_version, "lithium").await
                    }
                },
                async {
                    if loader == Loader::Paper {
                        Ok(None)
                    } else {
                        candidate(&state, loader, &game_version, "ferrite-core").await
                    }
                }
            )?
        } else {
            (None, None, None, None)
        };
    Ok(Json(OptimizationOptions {
        game_version,
        chunky,
        spark,
        spark_bundled,
        lithium,
        ferrite_core,
    }))
}

#[test]
fn only_modern_paper_bundles_spark() {
    assert!(!bundled_spark(ServerType::Paper, "1.20.6"));
    assert!(bundled_spark(ServerType::Paper, "1.21"));
    assert!(bundled_spark(ServerType::Paper, "26.1"));
    assert!(!bundled_spark(ServerType::Fabric, "1.21"));
}
