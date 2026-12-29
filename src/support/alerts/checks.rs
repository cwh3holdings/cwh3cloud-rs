//! The checks behind the alerts. Each gives a [`Finding`], or nothing when it can't tell.

use std::convert::Infallible;

use laravel::db;
use laravel::http::client;
use laravel::prelude::*;
use laravel::task;
use serde::Serialize;

use super::state::{Finding, State};
use crate::config::services::SharedServer;
use crate::models::{SetupStatus, Site};
use crate::support::aws::Aws;
use crate::support::background::{self, QueueStatus};
use crate::support::cpu_history::{self, HISTORY_PATH, Sample};
use crate::support::package_check::{self, PackageCheck};
use crate::support::shared_server::{self, Backup, Usage};
use crate::support::site_email::{Account, SiteEmail};

const MINUTE: i64 = 60;
const HOUR: i64 = 3600;

/// Two hours of CPU use above the plan's baseline is constant, not a spike.
const CPU_AVERAGE_SECONDS: i64 = 2 * HOUR;
/// Out of the 120 samples of two hours: fewer say too little.
const CPU_AVERAGE_SAMPLES: usize = 90;
const CPU_MAXED_SECONDS: i64 = 15 * MINUTE;
const CPU_MAXED_SAMPLES: usize = 12;
const CPU_MAXED_PERCENT: f64 = 90.0;
const MEMORY_PERCENT: u64 = 90;
const MEMORY_HOLD: i64 = 10 * MINUTE;
const DISK_PERCENT: u64 = 80;
const EMAIL_PERCENT: u64 = 80;
const JOB_WAITS_SECONDS: i64 = 15 * MINUTE;
const DOWN_HOLD: i64 = 3 * MINUTE;
/// The backup runs once a day, a little later or earlier each time.
const BACKUP_LATE_SECONDS: i64 = 26 * HOUR;

/// GitHub and the lists of security holes are sometimes out for hours.
const PACKAGE_CHECK_LATE_SECONDS: i64 = 48 * HOUR;

/// Asking each Site's queue starts a few programs, so it isn't done every minute.
const QUEUES_EVERY: i64 = 5 * MINUTE;
const EMAIL_EVERY: i64 = 15 * MINUTE;

/// The limits the Alerts page lists.
#[derive(Debug, Serialize)]
pub struct Limits {
    pub cpu_baseline: u32,
    pub memory_percent: u64,
    pub disk_percent: u64,
    pub email_percent: u64,
}

impl Limits {
    pub fn current() -> Self {
        Self {
            cpu_baseline: laravel::config().section::<SharedServer>().cpu_baseline,
            memory_percent: MEMORY_PERCENT,
            disk_percent: DISK_PERCENT,
            email_percent: EMAIL_PERCENT,
        }
    }
}

fn finding(key: impl Into<String>, is_problem: bool, hold: i64, title: impl Into<String>) -> Finding {
    Finding {
        key: key.into(),
        is_problem,
        hold,
        title: title.into(),
        detail: String::new(),
        path: "/".to_owned(),
    }
}

impl Finding {
    fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    fn path(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }
}

/// Runs the checks that are due. Without the database, only those about the server itself.
pub async fn run(state: &mut State, has_database: bool, now: i64) -> Vec<Finding> {
    let mut findings = vec![
        finding("postgres", !has_database, DOWN_HOLD, "Postgres isn't answering")
            .detail("Every Site needs it, so they are all likely down. The Sites aren't checked until it answers.")
            .path("/server/postgres"),
    ];
    let health = shared_server::health().await;
    // Postgres's own unit says it runs even when the database doesn't, so it is asked above.
    for service in health.services.iter().filter(|service| service.unit != "postgresql") {
        findings.push(
            finding(
                format!("service:{}", service.unit),
                !service.running,
                DOWN_HOLD,
                format!("{} has stopped", service.name),
            )
            .detail(match service.unit {
                "caddy" => "Caddy serves every Site, so none of them can be reached.",
                _ => "Deployments and Site setups wait until it runs again.",
            })
            .path(match service.unit {
                "caddy" => "/server/caddy",
                _ => "/server/queue-worker",
            }),
        );
    }
    findings.extend(memory(health.memory.as_ref()));
    findings.extend(disk(health.disk.as_ref()));
    findings.extend(backup(&health.nightly_backup, now));

    if let Ok(history) = tokio::fs::read_to_string(HISTORY_PATH).await {
        let baseline = laravel::config().section::<SharedServer>().cpu_baseline;
        findings.extend(cpu(&history, f64::from(baseline), now));
    }

    if has_database {
        match Site::query().order_by(Site::name).get().await {
            Ok(sites) => findings.extend(sites_checks(state, &sites, now).await),
            Err(error) => tracing::warn!(%error, "the Sites couldn't be checked for alerts"),
        }
    }
    findings
}

async fn sites_checks(state: &mut State, sites: &[Site], now: i64) -> Vec<Finding> {
    let mut findings = answering(sites).await;
    findings.extend(
        package_check::run_next(sites, now)
            .await
            .iter()
            .flat_map(|(site, check)| packages(site, check, now)),
    );
    if state.is_due("queues", QUEUES_EVERY, now) {
        // Jobs wait on purpose while a Site is in maintenance mode, and in a trial copy.
        for site in sites.iter().filter(|site| {
            !site.is_console() && !site.is_offline() && !site.is_in_maintenance() && !site.is_trial_copy()
        }) {
            if let Ok(Some(status)) = background::queue(site).await {
                findings.extend(queue(&site.name, &status));
            }
        }
        match console_queue().await {
            Ok(counts) => findings.extend(jobs(
                "console",
                "/server/queue-worker",
                counts.oldest,
                Some(counts.failed),
            )),
            Err(error) => tracing::warn!(%error, "the Console's queue couldn't be checked for alerts"),
        }
    }
    let sends_email = state.destination.is_some()
        || sites
            .iter()
            .any(|site| site.email_status == Some(SetupStatus::Succeeded));
    if sends_email
        && let Some(aws) = Aws::from_config()
        && state.is_due("email", EMAIL_EVERY, now)
        && let Some(account) = SiteEmail::new(aws).account().await
    {
        findings.extend(email(&account));
    }
    findings
}

/// Whether each deployed Site answers. Any answer but a server error counts, since an app needs no
/// `/up` page. All are asked side by side, in this task because the HTTP client needs its context.
async fn answering(sites: &[Site]) -> Vec<Finding> {
    let deployed: Vec<&Site> = sites
        .iter()
        .filter(|site| site.port > 0 && site.live_release.is_some() && !site.is_offline())
        .collect();
    let answers = task::map(&deployed, deployed.len().max(1), async |site| {
        let response = client::get(format!("http://127.0.0.1:{}/up", site.port))
            .timeout(5.seconds())
            .await;
        Ok::<_, Infallible>(match response {
            Ok(response) if response.status().as_u16() < 500 => None,
            // Laravel says so on every page, unless the app exempts its health page.
            Ok(response) if response.status().as_u16() == 503 && site.is_in_maintenance() => None,
            Ok(response) => Some(format!("It answers with an error ({}).", response.status().as_u16())),
            Err(_) => Some("It doesn't answer at all.".to_owned()),
        })
    })
    .await
    .unwrap_or_else(|never| match never {});

    deployed
        .iter()
        .zip(answers)
        .map(|(site, problem)| {
            finding(
                format!("site:{}", site.name),
                problem.is_some(),
                DOWN_HOLD,
                format!("{} is down", site.name),
            )
            .detail(problem.unwrap_or_default())
            .path(format!("/sites/{}/logs", site.name))
        })
        .collect()
}

/// Constant high use, and use at the limit. Time stolen by the cloud host counts as use: a server that
/// has spent its burst time is held to its baseline, and what it wanted beyond that shows as stolen.
fn cpu(history: &str, baseline: f64, now: i64) -> Vec<Finding> {
    let busy = |sample: &Sample| sample.used + sample.steal;
    let mut findings = Vec::new();

    let samples = cpu_history::samples(history, now - CPU_AVERAGE_SECONDS);
    if samples.len() >= CPU_AVERAGE_SAMPLES {
        let average = samples.iter().map(busy).sum::<f64>() / samples.len() as f64;
        findings.push(
            finding("cpu-constant", average > baseline, 0, "CPU is constantly high")
                .detail(format!(
                    "It averaged {average:.0}% over the last 2 hours. The server's plan can keep up {baseline:.0}%; above that it uses up saved burst time, and slows down once that is gone."
                ))
                .path("/server/cpu"),
        );
    }

    let samples = cpu_history::samples(history, now - CPU_MAXED_SECONDS);
    if samples.len() >= CPU_MAXED_SAMPLES {
        let is_maxed = samples.iter().all(|sample| busy(sample) > CPU_MAXED_PERCENT);
        findings.push(
            finding("cpu-maxed", is_maxed, 0, "CPU is at its limit")
                .detail(format!(
                    "It has been above {CPU_MAXED_PERCENT:.0}% for 15 minutes without a break."
                ))
                .path("/server/cpu"),
        );
    }
    findings
}

fn percent(usage: &Usage) -> Option<u64> {
    (usage.used_bytes * 100).checked_div(usage.total_bytes)
}

fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
}

fn memory(usage: Option<&Usage>) -> Option<Finding> {
    let usage = usage?;
    let percent = percent(usage)?;
    Some(
        finding(
            "memory",
            percent >= MEMORY_PERCENT,
            MEMORY_HOLD,
            "Memory is almost full",
        )
        .detail(format!(
            "{percent}% is used: {} of {}.",
            gigabytes(usage.used_bytes),
            gigabytes(usage.total_bytes)
        ))
        .path("/server/memory"),
    )
}

fn disk(usage: Option<&Usage>) -> Option<Finding> {
    let usage = usage?;
    let percent = percent(usage)?;
    Some(
        finding("disk", percent >= DISK_PERCENT, 0, "Disk is filling up").detail(format!(
            "{percent}% is used: {} of {}.",
            gigabytes(usage.used_bytes),
            gigabytes(usage.total_bytes)
        )),
    )
}

fn backup(backup: &Backup, now: i64) -> Option<Finding> {
    let is_late = backup
        .last_run
        .is_some_and(|last| now - last.as_second() > BACKUP_LATE_SECONDS);
    let detail = match backup.state {
        "failed" => "The last one failed. The Sites' databases have no fresh backup until one works.",
        "running" | "unknown" | "never" => return None,
        _ if is_late => "None has run for more than a day.",
        _ => "",
    };
    Some(
        finding(
            "backup",
            !detail.is_empty(),
            0,
            "The nightly database backup has a problem",
        )
        .detail(detail),
    )
}

/// Packages with serious security holes, and a check that hasn't worked for days.
fn packages(site: &str, check: &PackageCheck, now: i64) -> [Finding; 2] {
    let path = format!("/sites/{site}/security-updates");
    let names: Vec<&str> = check.serious().map(|package| package.name.as_str()).collect();
    let uses = match names.as_slice() {
        [only] => format!("It uses {only}, which has a serious security hole."),
        [first, second] => format!("It uses {first} and {second}, which have serious security holes."),
        [first, second, rest @ ..] => format!(
            "It uses {first}, {second} and {} more packages with serious security holes.",
            rest.len()
        ),
        [] => String::new(),
    };
    [
        finding(
            format!("packages:{site}"),
            !names.is_empty(),
            0,
            format!("{site} needs security updates"),
        )
        .detail(format!("{uses} Its Security updates page shows how to fix that."))
        .path(path.clone()),
        finding(
            format!("package-check:{site}"),
            check
                .failing_since
                .is_some_and(|since| now - since >= PACKAGE_CHECK_LATE_SECONDS),
            0,
            format!("{site}'s packages can't be checked for security holes"),
        )
        .detail(check.error.clone().unwrap_or_default())
        .path(path),
    ]
}

fn email(account: &Account) -> Vec<Finding> {
    let mut findings = Vec::new();
    if let Some(percent) = (account.sent_last_day * 100).checked_div(account.max_per_day) {
        findings.push(
            finding(
                "email-limit",
                percent >= EMAIL_PERCENT,
                0,
                "Email is close to its daily limit",
            )
            .detail(format!(
                "{} of the {} emails Amazon SES allows in 24 hours are sent. Past the limit it refuses email from every Site.",
                account.sent_last_day, account.max_per_day
            )),
        );
    }
    let detail = if !account.sending_enabled || account.enforcement == "SHUTDOWN" {
        "AWS has paused email for the whole account, so no Site can send any."
    } else if account.enforcement == "PROBATION" {
        "AWS has put the account under review, usually for bounces or complaints. It pauses email if that goes on."
    } else {
        ""
    };
    findings.push(
        finding(
            "email-reputation",
            !detail.is_empty(),
            0,
            "AWS has a problem with your email",
        )
        .detail(detail),
    );
    findings
}

/// A queue that is off is left alone: its jobs are meant to wait.
fn queue(site: &str, status: &QueueStatus) -> Vec<Finding> {
    let path = format!("/sites/{site}/queue");
    if !status.enabled {
        return ["queue-waiting", "queue-failing", "queue-worker"]
            .map(|check| finding(format!("{check}:{site}"), false, 0, ""))
            .into();
    }
    let mut findings = vec![
        finding(
            format!("queue-worker:{site}"),
            status.worker == "failed",
            0,
            format!("{site}'s queue worker keeps crashing"),
        )
        .detail("The server starts it again every few minutes. The Site's logs say why it stops.")
        .path(path.clone()),
    ];
    findings.extend(jobs(
        site,
        &path,
        Some(status.oldest.unwrap_or(0)),
        status.failed_last_hour,
    ));
    findings
}

/// Jobs waiting too long, and jobs that failed. `oldest` is how long the longest-waiting one has waited.
fn jobs(site: &str, path: &str, oldest: Option<i64>, failed: Option<u64>) -> Vec<Finding> {
    let waited = oldest.unwrap_or(0);
    let mut findings = vec![
        finding(
            format!("queue-waiting:{site}"),
            waited >= JOB_WAITS_SECONDS,
            0,
            format!("{site}'s queue isn't emptying"),
        )
        .detail(format!("A job has waited {} minutes to run.", waited / MINUTE))
        .path(path),
    ];
    if let Some(failed) = failed {
        findings.push(
            finding(
                format!("queue-failing:{site}"),
                failed > 0,
                0,
                format!("{site}'s jobs are failing"),
            )
            .detail(match failed {
                1 => "1 job failed in the last hour.".to_owned(),
                _ => format!("{failed} jobs failed in the last hour."),
            })
            .path(path),
        );
    }
    findings
}

#[derive(db::FromRow)]
struct ConsoleQueue {
    oldest: Option<i64>,
    failed: i64,
}

struct Counts {
    oldest: Option<i64>,
    failed: u64,
}

async fn console_queue() -> laravel::Result<Counts> {
    let row = db::query!(
        "SELECT (SELECT floor(extract(epoch FROM now() - min(available_at)))::bigint FROM jobs WHERE reserved_at IS NULL AND available_at <= now()) AS oldest, \
         (SELECT count(*) FROM failed_jobs WHERE failed_at > now() - interval '1 hour') AS failed"
    )
    .select_one_as::<ConsoleQueue>()
    .await?;
    Ok(Counts {
        oldest: row.as_ref().and_then(|row| row.oldest),
        failed: row.map_or(0, |row| row.failed.unsigned_abs()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support::background::queue_status;

    const NOW: i64 = 1_000_000;

    /// A sample every minute for `minutes`, up to now.
    fn history(minutes: i64, used: f64, steal: f64) -> String {
        (0..minutes)
            .rev()
            .map(|ago| format!("{} {used:.1} {steal:.1} 0.10\n", NOW - ago * MINUTE - 5))
            .collect()
    }

    fn problems(findings: Vec<Finding>) -> Vec<String> {
        findings
            .into_iter()
            .filter(|finding| finding.is_problem)
            .map(|finding| finding.key)
            .collect()
    }

    #[test]
    fn constant_cpu_use_is_told_from_spikes() {
        assert!(problems(cpu(&history(120, 4.0, 0.0), 10.0, NOW)).is_empty());
        assert_eq!(problems(cpu(&history(120, 14.0, 0.0), 10.0, NOW)), ["cpu-constant"]);
        // Held to its baseline, a server that wants more shows it as stolen time.
        assert_eq!(problems(cpu(&history(120, 9.0, 40.0), 10.0, NOW)), ["cpu-constant"]);

        // Five minutes flat out within two quiet hours is a spike.
        let spike = history(120, 2.0, 0.0)
            .lines()
            .take(115)
            .map(|line| format!("{line}\n"))
            .collect::<String>()
            + &history(5, 99.0, 0.0);
        assert!(problems(cpu(&spike, 10.0, NOW)).is_empty());

        assert_eq!(problems(cpu(&history(15, 95.0, 0.0), 10.0, NOW)), ["cpu-maxed"]);
        assert!(
            cpu(&history(5, 99.0, 0.0), 10.0, NOW).is_empty(),
            "too few samples to tell"
        );
    }

    #[test]
    fn memory_and_disk_have_their_own_limits() {
        let usage = |used_bytes| Usage {
            used_bytes,
            total_bytes: 100,
        };
        assert!(!memory(Some(&usage(89))).unwrap().is_problem);
        assert!(memory(Some(&usage(90))).unwrap().is_problem);
        assert!(!disk(Some(&usage(79))).unwrap().is_problem);
        assert!(disk(Some(&usage(80))).unwrap().is_problem);
        assert_eq!(disk(None), None);
    }

    #[test]
    fn a_failed_or_missing_backup_is_a_problem() {
        let at = |state, hours: i64| Backup {
            state,
            last_run: laravel::time::Timestamp::from_second(NOW - hours * HOUR).ok(),
            next_run: None,
        };
        assert!(!backup(&at("succeeded", 20), NOW).unwrap().is_problem);
        assert!(backup(&at("succeeded", 30), NOW).unwrap().is_problem);
        assert!(backup(&at("failed", 1), NOW).unwrap().is_problem);
        assert_eq!(backup(&at("running", 0), NOW), None);
    }

    #[test]
    fn email_warns_before_the_limit_and_when_aws_steps_in() {
        let account = |sent_last_day, enforcement: &str| Account {
            production: true,
            max_per_day: 200,
            sent_last_day,
            sending_enabled: true,
            enforcement: enforcement.to_owned(),
        };
        assert!(problems(email(&account(159, "HEALTHY"))).is_empty());
        assert_eq!(problems(email(&account(160, "HEALTHY"))), ["email-limit"]);
        assert_eq!(problems(email(&account(0, "PROBATION"))), ["email-reputation"]);
    }

    #[test]
    fn a_queue_is_a_problem_when_jobs_wait_or_fail_or_its_worker_crashes() {
        let check = |output: &str| problems(queue("demo", &queue_status(output)));

        assert!(check("enabled=yes\nworker=inactive\nwaiting=0\noldest=\nfailed_last_hour=0\n").is_empty());
        assert!(check("enabled=yes\nworker=active\noldest=899\nfailed_last_hour=missing\n").is_empty());
        assert_eq!(
            check("enabled=yes\nworker=failed\noldest=900\nfailed_last_hour=2\n"),
            ["queue-worker:demo", "queue-waiting:demo", "queue-failing:demo"]
        );
        assert!(
            check("enabled=no\nworker=inactive\noldest=9000\nfailed_last_hour=0\n").is_empty(),
            "jobs are meant to wait while the queue is off"
        );
    }
}
