use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::process::{Process, ProcessTimedOut};
use laravel::validation::invalid;
use serde::Serialize;

use crate::models::Site;
use crate::support::site_database::{self, SCRIPT};
use crate::support::site_query::{self, Outcome};

/// The Site's rows, to browse and edit, and a box to run SQL on its database.
pub async fn show(site: Site) -> laravel::Result<Page> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }

    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "schema"])
        .timeout(30.seconds())
        .run()
        .await?;
    let tables = result
        .successful()
        .then(|| site_database::tables(&result.output()))
        .flatten();

    Ok(inertia::render(
        "sites/Data",
        props! {
            tables,
            site,
        },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct RunQuery {
    #[validate(required, max_length(65536))]
    sql: String,
    /// Set by "Run and change data", after a read of the same statement was refused because it changes data.
    #[serde(default)]
    change: bool,
    /// The Site's name, typed to run a statement that drops or empties something.
    confirm: Option<String>,
}

#[derive(Serialize)]
pub struct QueryResult {
    #[serde(flatten)]
    outcome: Outcome,
    /// Whether the statement drops or empties something, so running it as a change needs the Site's name typed.
    drastic: bool,
    /// What the backup taken just before a drastic statement is called on the Backups page.
    backed_up_as: Option<String>,
    /// The one table the rows came from, as plain columns, so the page can let them be edited.
    source_table: Option<String>,
}

/// Runs one statement as the Site's own database role. It only reads unless `change` is set, and
/// one that drops or empties something also needs the Site's name typed, and is backed up first.
pub async fn store(site: Site, Valid(form): Valid<RunQuery>) -> laravel::Result<Json<QueryResult>> {
    if site.is_console() {
        return Err(laravel::abort(404));
    }
    let statement = match site_query::statement(&form.sql) {
        Ok(statement) => statement,
        Err(problem) => invalid!(sql => problem),
    };

    let mut backed_up_as = None;
    if form.change {
        if site.is_busy().await? {
            invalid!(sql => "Wait for the current setup, Deployment or Revert to finish, then run it.");
        }
        if statement.is_drastic {
            if form.confirm.as_deref().map(str::trim) != Some(site.name.as_str()) {
                invalid!(confirm => format!("Type {} to run it.", site.name));
            }
            match back_up(&site).await? {
                Ok(name) => backed_up_as = Some(name),
                Err(reason) => {
                    let message =
                        format!("The database couldn't be backed up first, so the statement didn't run. {reason}");
                    return Ok(Json(QueryResult {
                        outcome: Outcome::Failed {
                            message: message.trim_end().to_owned(),
                            changes_data: false,
                        },
                        drastic: true,
                        backed_up_as,
                        source_table: None,
                    }));
                }
            }
        }
    }

    let mode = if form.change { "write" } else { "read" };
    let kind = if statement.returns_rows { "rows" } else { "run" };
    let run = Process::new(["sudo", "-n", SCRIPT, &site.name, "query", mode, kind])
        .input(statement.sql)
        .timeout(2.minutes())
        .run()
        .await;
    let outcome = match run {
        Ok(result) if result.failed() => {
            tracing::warn!(site = %site.name, mode, "a query on the Data page failed");
            site_query::failure(&result.error_output())
        }
        Ok(result) if statement.returns_rows => site_query::rows(&result.output()),
        Ok(result) => Outcome::Done {
            message: result.output().trim_end().to_owned(),
        },
        Err(error) if error.downcast_ref::<ProcessTimedOut>().is_some() => Outcome::Failed {
            message: "The Shared Server didn't answer within 2 minutes.".to_owned(),
            changes_data: false,
        },
        Err(error) => return Err(error),
    };

    let source_table = match outcome {
        Outcome::Rows { .. } => site_query::source_table(&form.sql),
        _ => None,
    };

    Ok(Json(QueryResult {
        outcome,
        drastic: statement.is_drastic,
        backed_up_as,
        source_table,
    }))
}

/// Backs the database up as the nightly backup does. The backup's name, or why it failed.
async fn back_up(site: &Site) -> laravel::Result<Result<String, String>> {
    let result = Process::new(["sudo", "-n", SCRIPT, &site.name, "backup"])
        .timeout(10.minutes())
        .run()
        .await?;
    let last_line = |text: &str| text.trim().lines().last().unwrap_or_default().to_owned();
    if result.failed() {
        return Ok(Err(last_line(&result.error_output())));
    }
    // "Backed up demo (20261221T201500Z)."
    let output = last_line(&result.output());
    let name = output
        .rsplit_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map_or(output.clone(), |(name, _)| name.to_owned());

    Ok(Ok(name))
}
