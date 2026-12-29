use std::time::Duration;

use laravel::model::update;
use laravel::prelude::*;
use laravel::process::{self, Process};
use laravel::queue::{Queueable, job};

use crate::models::{SetupStatus, SiteMove};
use crate::support::aws::Aws;
use crate::support::site_aws::SiteAws;
use crate::support::{console_name, site_environment};

/// How often, 5 seconds apart, to try a new key. IAM needs a moment before AWS knows it.
const KEY_ATTEMPTS: usize = 12;

/// How much longer to wait once one part of AWS knows the key, so the others do too. The Site keeps
/// using its old key meanwhile.
const SPREAD_SECONDS: u64 = 8;

/// Gives a Site that moved here a new AWS key, and deletes the one it came with, which is also in
/// the `.env` left on the other server.
///
/// The old key is only deleted once the Site answers with the new one. Safe to repeat.
#[derive(Queueable)]
pub struct RenewSiteKey {
    pub site_move: SiteMove,
}

impl RenewSiteKey {
    pub async fn queue(site_move: &mut SiteMove) -> laravel::Result<()> {
        update!(site_move {
            key_status: Some(SetupStatus::Running),
            key_output: String::new(),
        })
        .await?;
        Self {
            site_move: site_move.clone(),
        }
        .dispatch()
        .await?;

        Ok(())
    }
}

#[job(tries = 1, timeout = 6.minutes())]
impl RenewSiteKey {
    async fn handle(self) -> laravel::Result<()> {
        let Some(mut site_move) = SiteMove::find(self.site_move.id).await? else {
            return Ok(());
        };
        let (status, output) = match renew(&site_move).await? {
            Ok(()) => (
                SetupStatus::Succeeded,
                "The Site uses a new AWS key. The old one is deleted.".to_owned(),
            ),
            Err(reason) => (SetupStatus::Failed, reason),
        };

        update!(site_move {
            key_status: Some(status),
            key_output: output,
        })
        .await
    }

    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        let Some(mut site_move) = SiteMove::find(self.site_move.id).await? else {
            return Ok(());
        };

        update!(site_move {
            key_status: Some(SetupStatus::Failed),
            key_output: format!("Stopped: {error}"),
        })
        .await
    }
}

async fn renew(site_move: &SiteMove) -> laravel::Result<Result<(), String>> {
    let Some(site) = site_move.moved_site().await? else {
        return Ok(Err("The Site isn't on this server any more.".to_owned()));
    };
    let (Some(aws), Some(console)) = (Aws::from_config(), console_name::current()) else {
        return Ok(Err("The Console has no AWS key.".to_owned()));
    };
    let iam = SiteAws::new(aws);
    let ids = match iam.check_owner(&site, &console).await {
        Ok(true) => iam.key_ids(&site).await,
        Ok(false) => return Ok(Err("The Site's IAM user isn't in AWS any more.".to_owned())),
        Err(refusal) => Err(refusal),
    };
    let ids = match ids {
        Ok(ids) => ids,
        Err(refusal) => return Ok(Err(refusal.message)),
    };

    let current = process::run(["sudo", "-n", site_environment::SCRIPT, &site.name, "show"]).await?;
    let settings = match site_environment::parse(&current.output()) {
        Ok(settings) if current.successful() => settings,
        _ => return Ok(Err("The Site's .env couldn't be read.".to_owned())),
    };
    let value = |key: &str| {
        settings
            .iter()
            .rev()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    let (old_id, old_secret) = (value("AWS_ACCESS_KEY_ID"), value("AWS_SECRET_ACCESS_KEY"));
    if !ids.contains(&old_id) {
        return Ok(Err(
            "The AWS key in the Site's .env isn't one of its own IAM user's, so nothing was changed.".to_owned(),
        ));
    }

    // A user can have two keys. One the Site doesn't use is left from an earlier try.
    for unused in ids.iter().filter(|id| **id != old_id) {
        if let Err(refusal) = iam.delete_key(&site, unused).await {
            return Ok(Err(refusal.message));
        }
    }
    let key = match iam.create_key(&site).await {
        Ok(key) => key,
        Err(refusal) => return Ok(Err(refusal.message)),
    };
    if !works(&key.id, &key.secret).await {
        return Ok(Err(
            "AWS doesn't accept the new key yet, so the Site keeps its old one. Try again in a minute.".to_owned(),
        ));
    }

    // Also under any other name the app may have given the same key.
    let mut env = current.output().into_owned();
    for (name, value) in &settings {
        if *value == old_id {
            env = site_environment::set_value(&env, name, &key.id);
        } else if !old_secret.is_empty() && *value == old_secret {
            env = site_environment::set_value(&env, name, &key.secret);
        }
    }
    let saved = Process::new([
        "sudo",
        "-n",
        site_environment::SCRIPT,
        &site.name,
        "save",
        &site_environment::sha256(&current.output()),
    ])
    .input(env)
    .timeout(2.minutes())
    .run()
    .await?;
    if saved.failed() {
        return Ok(Err(if saved.output().contains("Saved the .env.") {
            "The new key is in the Site's .env, but the Site isn't answering, so the old key still works too. \
             See its Logs page, then try again."
                .to_owned()
        } else {
            "The Site's .env couldn't be saved, so the Site keeps its old key.".to_owned()
        }));
    }

    Ok(iam.delete_key(&site, &old_id).await.map_err(|refusal| {
        format!(
            "The Site uses its new key, but the old one couldn't be deleted. {}",
            refusal.message
        )
    }))
}

/// Whether AWS accepts the key, once it had time to spread.
async fn works(id: &str, secret: &str) -> bool {
    for attempt in 0..KEY_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(5)).await;
        }
        let mut aws = SiteAws::new(Aws::with_key(id.to_owned(), secret.to_owned()));
        if aws.account_id().await.is_ok() {
            tokio::time::sleep(Duration::from_secs(SPREAD_SECONDS)).await;
            return true;
        }
    }

    false
}
