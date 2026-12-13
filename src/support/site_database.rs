//! Reads what `cwh3-site-database` reports about a Site's database.

use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// The database's size and open connections, from `cwh3-site-database NAME info`.
#[derive(Debug, Default, PartialEq, Serialize)]
pub struct DatabaseInfo {
    pub size: Option<u64>,
    pub connections: Option<u64>,
}

/// A table in the Site's public schema, from `cwh3-site-database NAME schema`.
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
    pub taken_at: Timestamp,
    pub size: u64,
}

pub fn info(output: &str) -> DatabaseInfo {
    let mut info = DatabaseInfo::default();
    for (key, value) in output.lines().filter_map(|line| line.split_once('=')) {
        match key.trim() {
            "size" => info.size = value.trim().parse().ok(),
            "connections" => info.connections = value.trim().parse().ok(),
            _ => {}
        }
    }

    info
}

/// The tables, or `None` when the output isn't the JSON the script prints.
pub fn tables(output: &str) -> Option<Vec<Table>> {
    serde_json::from_str(output.trim()).ok()
}

/// The backups, newest first. Lines that don't read as one are left out.
pub fn backups(output: &str) -> Vec<Backup> {
    output
        .lines()
        .filter_map(|line| {
            let (stamp, size) = line.trim().split_once(' ')?;
            Some(Backup {
                taken_at: backup_time(stamp)?,
                size: size.trim().parse().ok()?,
            })
        })
        .collect()
}

/// A backup's name, like `20261213T030000Z`, as a time.
fn backup_time(stamp: &str) -> Option<Timestamp> {
    if stamp.len() != 16 || !stamp.ends_with('Z') || stamp.as_bytes()[8] != b'T' {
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
                connections: Some(2)
            }
        );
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
    }
}
