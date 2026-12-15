//! Reads what `cwh3-site-inspect` reports about a Site's failed queue jobs and migrations.

use serde::{Deserialize, Serialize};

/// A queue job that failed for good, from `cwh3-site-inspect NAME failed-jobs`.
#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub struct FailedJob {
    pub id: u64,
    pub queue: Option<String>,
    pub failed_at: Option<String>,
    pub job: Option<String>,
    #[serde(default)]
    pub error: String,
}

/// A migration recorded in the Site's `migrations` table.
#[derive(Debug, PartialEq, Serialize)]
pub struct RanMigration {
    pub migration: String,
    pub batch: u64,
}

/// What `cwh3-site-inspect NAME migrations` printed: the ran migrations (`None` when there is no
/// migrations table), and the migrations compiled into the live Deployment.
#[derive(Debug, Default, PartialEq)]
pub struct Migrations {
    pub ran: Option<Vec<RanMigration>>,
    pub files: Vec<String>,
}

/// The failed jobs, newest first, or `None` when the output isn't what the script prints. A
/// Site with no `failed_jobs` table has none.
pub fn failed_jobs(output: &str) -> Option<Vec<FailedJob>> {
    match output.trim() {
        "missing" => Some(Vec::new()),
        json => serde_json::from_str(json).ok(),
    }
}

pub fn migrations(output: &str) -> Migrations {
    let mut migrations = Migrations {
        ran: Some(Vec::new()),
        files: Vec::new(),
    };
    for line in output.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            ["table=missing"] => migrations.ran = None,
            ["ran", batch, name] => {
                if let (Some(ran), Ok(batch)) = (migrations.ran.as_mut(), batch.parse()) {
                    ran.push(RanMigration {
                        migration: name.to_owned(),
                        batch,
                    });
                }
            }
            ["file", name] => migrations.files.push(name.to_owned()),
            _ => {}
        }
    }

    migrations
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_jobs_read_the_json_or_a_missing_table() {
        let jobs = failed_jobs(
            r#"[{"id":7,"queue":"default","failed_at":"2026-12-15T10:00:00","job":"app::jobs::SendWelcome","error":"boom"}]"#,
        )
        .unwrap();

        assert_eq!(jobs[0].id, 7);
        assert_eq!(jobs[0].job.as_deref(), Some("app::jobs::SendWelcome"));
        assert_eq!(jobs[0].error, "boom");
        assert_eq!(failed_jobs("missing\n"), Some(vec![]));
        assert_eq!(failed_jobs("psql: error"), None);
    }

    #[test]
    fn migrations_read_the_ran_and_file_lines() {
        let migrations = migrations(
            "ran\t1\t0001_01_01_000000_create_users_table\nran\tx\tbroken\nfile\t0001_01_01_000000_create_users_table\nfile\t2026_12_15_000000_create_posts_table\n",
        );

        assert_eq!(
            migrations.ran,
            Some(vec![RanMigration {
                migration: "0001_01_01_000000_create_users_table".to_owned(),
                batch: 1
            }])
        );
        assert_eq!(migrations.files.len(), 2);

        let missing = super::migrations("table=missing\nfile\t0001_01_01_000000_create_users_table\n");
        assert_eq!(missing.ran, None);
        assert_eq!(missing.files.len(), 1);
    }
}
