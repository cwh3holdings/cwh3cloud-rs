//! The Shared Server's Postgres, as the Console's own connection sees it.

use laravel::db;
use laravel::time::Timestamp;
use serde::Serialize;

/// Postgres itself and every database in it.
#[derive(Debug, Serialize)]
pub struct PostgresStatus {
    pub version: String,
    pub started_at: Option<Timestamp>,
    pub connections: i64,
    pub databases: Vec<Database>,
}

/// One database. `size` is `None` when the Console may not read it, which
/// happens until bootstrap grants it Postgres' statistics role.
#[derive(Debug, Serialize, db::FromRow)]
pub struct Database {
    pub name: String,
    pub owner: String,
    pub size: Option<i64>,
    pub connections: i64,
}

/// The database called `name`, as `status` lists it: a Site's is named after the Site. `None`
/// when there is none, or the Console can't reach Postgres.
pub async fn database(name: &str) -> Option<Database> {
    status()
        .await?
        .databases
        .into_iter()
        .find(|database| database.name == name)
}

/// Whether the database answers a query within a few seconds.
pub async fn answers() -> bool {
    let query = async { db::query!("SELECT 1").scalar::<i32>().await };
    matches!(
        tokio::time::timeout(std::time::Duration::from_secs(10), query).await,
        Ok(Ok(_))
    )
}

/// Postgres' version, uptime, connections and databases, or `None` when the
/// Console can't reach it.
pub async fn status() -> Option<PostgresStatus> {
    let server = db::query!(
        "SELECT current_setting('server_version') AS version,
                extract(epoch FROM pg_postmaster_start_time())::bigint AS started_at,
                (SELECT count(*) FROM pg_stat_activity WHERE backend_type = 'client backend') AS connections"
    )
    .select_one()
    .await
    .ok()??;
    let databases = db::query!(
        "SELECT d.datname AS name,
                pg_get_userbyid(d.datdba) AS owner,
                CASE WHEN has_database_privilege(d.oid, 'CONNECT') OR pg_has_role('pg_read_all_stats', 'USAGE')
                     THEN pg_database_size(d.oid) END AS size,
                (SELECT count(*) FROM pg_stat_activity a WHERE a.datid = d.oid) AS connections
         FROM pg_database d
         WHERE NOT d.datistemplate
         ORDER BY d.datname"
    )
    .select_as::<Database>()
    .await
    .ok()?;

    let version: String = server.try_get("version").ok()?;
    let started_at: Option<i64> = server.try_get("started_at").ok()?;

    Some(PostgresStatus {
        // "16.4 (Ubuntu 16.4-1.pgdg24.04+1)" reads as 16.4.
        version: version.split_whitespace().next().unwrap_or_default().to_owned(),
        started_at: started_at.and_then(|seconds| Timestamp::from_second(seconds).ok()),
        connections: server.try_get("connections").ok()?,
        databases,
    })
}
