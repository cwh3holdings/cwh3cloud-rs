use laravel::auth::Authenticatable;
use laravel::hash::PasswordHash;
use laravel::model::{create, model, update};
use laravel::str;
use laravel::time::Timestamp;

use crate::models::Site;
use crate::support::site_environment::sha256;

/// A token a coding agent, such as one working on a Site's repository, uses to read that one
/// Site's state from the Console's MCP server at `/mcp`. It is shown once when it is made; only
/// its SHA-256 hash is kept. It can only read, and only about its own Site.
#[model]
pub struct AgentToken {
    pub id: u64,
    pub site_id: u64,
    /// Who or what uses it, such as "Laptop".
    pub name: String,
    #[serde(skip)]
    pub token_hash: String,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

impl AgentToken {
    /// Every token starts with this, so a leaked one is easy to recognise.
    pub const PREFIX: &str = "cwh3_";

    /// `last_used_at` is written at most this often, so a busy agent doesn't write on every call.
    const LAST_USED_EVERY_SECONDS: i64 = 60;

    /// Makes a token for a Site. Returns the token itself, which is never stored, with its record.
    pub async fn issue(site: &Site, name: &str) -> laravel::Result<(String, AgentToken)> {
        let token = format!("{}{}", Self::PREFIX, str::random(48));
        let record = create!(AgentToken {
            site_id: site.id,
            name: name,
            token_hash: sha256(&token),
        })
        .await?;

        Ok((token, record))
    }

    /// The saved token a bearer token is, if any.
    pub async fn find_by_token(token: &str) -> laravel::Result<Option<AgentToken>> {
        if !token.starts_with(Self::PREFIX) {
            return Ok(None);
        }
        AgentToken::query()
            .filter(AgentToken::token_hash.eq(sha256(token)))
            .first()
            .await
    }

    /// Notes that the token was just used, at most once a minute.
    pub async fn mark_used(&mut self) -> laravel::Result<()> {
        let now = Timestamp::now();
        let recently = self
            .last_used_at
            .is_some_and(|used| now.as_second() - used.as_second() < Self::LAST_USED_EVERY_SECONDS);
        if recently {
            return Ok(());
        }
        let token = self;
        update!(token {
            last_used_at: Some(now)
        })
        .await?;

        Ok(())
    }
}

/// Lets `Authenticate::via` log a token in. Tokens have no password and no remember cookie.
impl Authenticatable for AgentToken {
    type Id = u64;

    fn auth_id(&self) -> u64 {
        self.id
    }

    fn auth_password(&self) -> Option<&PasswordHash> {
        None
    }

    fn remember_token(&self) -> Option<&str> {
        None
    }
}
