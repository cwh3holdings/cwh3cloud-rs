use laravel::model::{create, model, update};
use laravel::prelude::*;
use laravel::time::Timestamp;
use serde::{Deserialize, Serialize};

/// What the Console answered when Caddy asked whether it may get a Domain a certificate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum AskAnswer {
    /// Yes: the Domain is a Site's and its DNS points at this server.
    Allowed,
    /// No: no Site has this Domain.
    UnknownDomain,
    /// No, not yet: the Domain's DNS doesn't point at this server.
    DnsElsewhere,
}

/// Caddy's questions about one Domain that got the same answer one after another, kept as one
/// row with a count, so a busy Domain waiting for its DNS adds no rows. Caddy logs its own side
/// of these only at debug level, so this is the one place they show.
#[model]
pub struct CertificateAsk {
    pub id: u64,
    pub domain: String,
    pub answer: AskAnswer,
    /// How many times in a row Caddy got this answer.
    pub times: i32,
    pub last_asked_at: Timestamp,
    /// When Caddy first got this answer.
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl CertificateAsk {
    /// Rows older than this are deleted as new ones come.
    pub const KEEP_DAYS: i64 = 30;

    /// Notes Caddy's question about `domain` and the answer it got.
    pub async fn record(domain: &str, answer: AskAnswer) -> laravel::Result<()> {
        let now = Timestamp::now();
        let newest = CertificateAsk::query()
            .filter(CertificateAsk::domain.eq(domain))
            .order_by(CertificateAsk::id.desc())
            .first()
            .await?;
        if let Some(mut newest) = newest.filter(|newest| newest.answer == answer) {
            let times = newest.times.saturating_add(1);
            let row = &mut newest;
            update!(row {
                times: times,
                last_asked_at: now,
            })
            .await?;
            return Ok(());
        }

        create!(CertificateAsk {
            domain: domain,
            answer: answer,
            times: 1,
            last_asked_at: now,
        })
        .await?;

        let cutoff = Timestamp::from_second(now.as_second() - Self::KEEP_DAYS * 86_400)?;
        CertificateAsk::query()
            .filter(CertificateAsk::last_asked_at.lt(cutoff))
            .delete()
            .await?;

        Ok(())
    }

    /// The newest answers for `domain`, newest first.
    pub async fn recent(domain: &str, limit: u64) -> laravel::Result<Vec<CertificateAsk>> {
        CertificateAsk::query()
            .filter(CertificateAsk::domain.eq(domain))
            .order_by(CertificateAsk::id.desc())
            .limit(limit)
            .get()
            .await
    }
}
