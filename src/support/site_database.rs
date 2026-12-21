//! A Site's database as `cwh3-site-database` reports it, and the Console's own.

use laravel::db;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// The root script the Console runs through sudo for a Site's database (docs/adr/0006).
pub const SCRIPT: &str = "/opt/cwh3/bin/cwh3-site-database";

/// The database's size and open connections, and where its new backups are kept, from
/// `cwh3-site-database NAME info`. The Backups page reads only where they are kept.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct DatabaseInfo {
    pub size: Option<u64>,
    pub connections: Option<u64>,
    /// Whether new backups go to the backups bucket in S3 (`Some(false)`: they stay on the server).
    pub backups_in_s3: Option<bool>,
}

/// A table in the Site's database, from `cwh3-site-database NAME schema`: named `schema.table`
/// outside the public schema, like `audit.entries`.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct Table {
    pub name: String,
    #[serde(default)]
    pub columns: Vec<Column>,
    #[serde(default)]
    pub foreign_keys: Vec<ForeignKey>,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct Column {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub nullable: bool,
    pub primary: bool,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct ForeignKey {
    pub columns: Vec<String>,
    pub foreign_table: String,
    pub foreign_columns: Vec<String>,
}

/// A dump of the database, from `cwh3-site-database NAME backups`.
#[derive(Debug, PartialEq, Serialize)]
pub struct Backup {
    /// What the script calls it, and what a restore is given.
    pub name: String,
    pub taken_at: Timestamp,
    pub size: u64,
    /// Taken by a restore just before it replaced the database, so restoring this undoes it.
    pub before_restore: bool,
    /// In the backups bucket in S3, rather than on the Shared Server.
    pub in_s3: bool,
}

pub fn info(output: &str) -> DatabaseInfo {
    let mut info = DatabaseInfo::default();
    for (key, value) in output.lines().filter_map(|line| line.split_once('=')) {
        match key.trim() {
            "size" => info.size = value.trim().parse().ok(),
            "connections" => info.connections = value.trim().parse().ok(),
            "backups_in" => info.backups_in_s3 = Some(value.trim() == "s3"),
            _ => {}
        }
    }

    info
}

/// The tables, or `None` when the output isn't the JSON the script prints.
pub fn tables(output: &str) -> Option<Vec<Table>> {
    serde_json::from_str(output.trim()).ok()
}

/// The Console's own tables, read over its own connection, in the same shape as the script's
/// `schema` prints (keep the two queries alike). `None` when the query fails.
pub async fn console_tables() -> Option<Vec<Table>> {
    let row = db::query!(
        "SELECT coalesce(json_agg(t.tbl ORDER BY t.schema, t.relname), '[]')::text AS tables FROM (
           SELECT n.nspname AS schema, c.relname, json_build_object(
             'name', CASE WHEN n.nspname = 'public' THEN c.relname ELSE n.nspname || '.' || c.relname END,
             'columns', (SELECT coalesce(json_agg(json_build_object(
                 'name', a.attname,
                 'type', ty.typname,
                 'nullable', NOT a.attnotnull,
                 'primary', coalesce(a.attnum = ANY (p.indkey), false)) ORDER BY a.attnum), '[]')
               FROM pg_attribute a
               JOIN pg_type ty ON ty.oid = a.atttypid
               LEFT JOIN pg_index p ON p.indrelid = c.oid AND p.indisprimary
               WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped),
             'foreign_keys', (SELECT coalesce(json_agg(json_build_object(
                 'columns', (SELECT json_agg(f.attname ORDER BY k.ord)
                             FROM unnest(con.conkey) WITH ORDINALITY AS k(attnum, ord)
                             JOIN pg_attribute f ON f.attrelid = con.conrelid AND f.attnum = k.attnum),
                 'foreign_table', CASE WHEN fn.nspname = 'public' THEN ft.relname ELSE fn.nspname || '.' || ft.relname END,
                 'foreign_columns', (SELECT json_agg(f.attname ORDER BY k.ord)
                             FROM unnest(con.confkey) WITH ORDINALITY AS k(attnum, ord)
                             JOIN pg_attribute f ON f.attrelid = con.confrelid AND f.attnum = k.attnum))
                 ORDER BY con.conname), '[]')
               FROM pg_constraint con
               JOIN pg_class ft ON ft.oid = con.confrelid
               JOIN pg_namespace fn ON fn.oid = ft.relnamespace
               WHERE con.conrelid = c.oid AND con.contype = 'f')) AS tbl
           FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
           WHERE c.relkind IN ('r', 'p')
             AND n.nspname <> 'information_schema' AND n.nspname NOT LIKE 'pg\\_%'
             AND NOT EXISTS (SELECT 1 FROM pg_depend d WHERE d.objid = c.oid AND d.deptype = 'e')
         ) t"
    )
    .select_one()
    .await
    .ok()??;
    let json: String = row.try_get("tables").ok()?;

    tables(&json)
}

/// The backups, newest first. Lines that don't read as one are left out.
pub fn backups(output: &str) -> Vec<Backup> {
    output
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let (name, size) = (words.next()?, words.next()?);
            // Older scripts list no place: those backups are on the server.
            let in_s3 = match words.next() {
                None | Some("server") => false,
                Some("s3") => true,
                Some(_) => return None,
            };
            let (stamp, before_restore) = match name.strip_suffix(BEFORE_RESTORE) {
                Some(stamp) => (stamp, true),
                None => (name, false),
            };
            Some(Backup {
                name: name.to_owned(),
                taken_at: backup_time(stamp)?,
                size: size.parse().ok()?,
                before_restore,
                in_s3,
            })
        })
        .collect()
}

/// What the script adds to the name of the backup a restore takes first.
const BEFORE_RESTORE: &str = "-before-restore";

/// Whether `name` is a backup's name as the script lists it, so it is safe to pass to a restore.
pub fn is_backup_name(name: &str) -> bool {
    backup_time(name.strip_suffix(BEFORE_RESTORE).unwrap_or(name)).is_some()
}

/// A backup's name, like `20261213T030000Z`, as a time.
fn backup_time(stamp: &str) -> Option<Timestamp> {
    let digits = |range: std::ops::Range<usize>| stamp[range].bytes().all(|byte| byte.is_ascii_digit());
    if stamp.len() != 16
        || !stamp.is_ascii()
        || !stamp.ends_with('Z')
        || stamp.as_bytes()[8] != b'T'
        || !digits(0..8)
        || !digits(9..15)
    {
        return None;
    }
    let iso = format!(
        "{}-{}-{}T{}:{}:{}Z",
        &stamp[0..4],
        &stamp[4..6],
        &stamp[6..8],
        &stamp[9..11],
        &stamp[11..13],
        &stamp[13..15]
    );

    iso.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_reads_the_size_and_connections() {
        assert_eq!(
            info("size=8540963\nconnections=2\n"),
            DatabaseInfo {
                size: Some(8_540_963),
                connections: Some(2),
                backups_in_s3: None,
            }
        );
        assert_eq!(info("backups_in=s3\n").backups_in_s3, Some(true));
        assert_eq!(info("backups_in=server\n").backups_in_s3, Some(false));
        assert_eq!(info(""), DatabaseInfo::default());
    }

    #[test]
    fn tables_read_the_schema_json() {
        let tables = tables(
            r#"[{"name":"posts","columns":[{"name":"id","type":"bigint","nullable":false,"primary":true},{"name":"user_id","type":"bigint","nullable":false,"primary":false}],"foreign_keys":[{"columns":["user_id"],"foreign_table":"users","foreign_columns":["id"]}]}]"#,
        )
        .unwrap();

        assert_eq!(tables[0].name, "posts");
        assert_eq!(tables[0].columns[0].kind, "bigint");
        assert!(tables[0].columns[0].primary);
        assert_eq!(tables[0].foreign_keys[0].foreign_table, "users");
        assert_eq!(super::tables("[]"), Some(vec![]));
        assert_eq!(super::tables("psql: error"), None);
    }

    #[test]
    fn backups_read_each_dump_and_skip_anything_else() {
        let backups = backups("20261213T030412Z 52311\nnot-a-dump 12\n20261212T030000Z x\n");

        assert_eq!(backups.len(), 1);
        assert_eq!(backups[0].taken_at.to_string(), "2026-12-13T03:04:12Z");
        assert_eq!(backups[0].size, 52_311);
        assert_eq!(backups[0].name, "20261213T030412Z");
        assert!(!backups[0].before_restore);
        assert!(!backups[0].in_s3);
    }

    #[test]
    fn backups_say_whether_they_are_in_s3() {
        let backups = backups("20261215T030000Z 70 s3\n20261214T030000Z 60 server\n20261213T030000Z 50 elsewhere\n");

        assert_eq!(backups.len(), 2);
        assert!(backups[0].in_s3);
        assert!(!backups[1].in_s3);
    }

    #[test]
    fn a_backup_taken_before_a_restore_is_marked() {
        let backups = backups(
            "20261214T101500Z-before-restore 60000
",
        );

        assert_eq!(backups[0].name, "20261214T101500Z-before-restore");
        assert_eq!(backups[0].taken_at.to_string(), "2026-12-14T10:15:00Z");
        assert!(backups[0].before_restore);
    }

    #[test]
    fn only_backup_names_pass_as_one() {
        assert!(is_backup_name("20261213T030412Z"));
        assert!(is_backup_name("20261213T030412Z-before-restore"));
        assert!(!is_backup_name("20261213T030412Z-other"));
        assert!(!is_backup_name("2026121xT030412Z"));
        assert!(!is_backup_name("../../etc/passwd"));
        assert!(!is_backup_name(""));
    }
}
