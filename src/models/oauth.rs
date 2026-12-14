//! The OAuth 2.1 records behind "Add custom connector": an app such as Claude registers itself as
//! an [`OauthClient`], the person approves it in the Console, which hands the app a one-time
//! [`OauthCode`], and the app trades that code for an [`OauthGrant`]: a short-lived access token
//! for the MCP server and a refresh token. Only SHA-256 hashes of codes and tokens are kept.

use laravel::db::Json;
use laravel::model::{create, model, update};
use laravel::str;
use laravel::time::Timestamp;
use sha2::{Digest, Sha256};

use crate::support::site_environment::sha256;

/// An app that registered itself to ask for access, through dynamic client registration.
#[model]
pub struct OauthClient {
    pub id: u64,
    /// The public id the app sends; it has no secret.
    pub client_id: String,
    /// The name the app gave itself, such as "Claude". Shown on the approval page.
    pub name: String,
    pub redirect_uris: Json<Vec<String>>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A one-time code the Console hands an app after the person approves it.
#[model]
pub struct OauthCode {
    pub id: u64,
    pub oauth_client_id: u64,
    pub user_id: u64,
    #[serde(skip)]
    pub code_hash: String,
    /// The PKCE S256 challenge the app sent with the authorization request.
    pub code_challenge: String,
    pub redirect_uri: String,
    pub expires_at: Timestamp,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// An approved app's read-only access to every Site through the MCP server, until it is revoked
/// or its refresh token goes unused for too long.
#[model]
pub struct OauthGrant {
    pub id: u64,
    pub oauth_client_id: u64,
    pub user_id: u64,
    #[serde(skip)]
    pub access_token_hash: String,
    pub access_expires_at: Timestamp,
    #[serde(skip)]
    pub refresh_token_hash: String,
    pub refresh_expires_at: Timestamp,
    pub last_used_at: Option<Timestamp>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// A fresh access token and refresh token, which are never stored.
pub struct IssuedTokens {
    pub access_token: String,
    pub refresh_token: String,
}

impl OauthClient {
    /// Registered apps that never got as far as an approval are removed after this long.
    pub const UNUSED_FOR_SECONDS: i64 = 24 * 60 * 60;

    pub async fn register(name: &str, redirect_uris: Vec<String>) -> laravel::Result<OauthClient> {
        create!(OauthClient {
            client_id: format!("cwh3c_{}", str::random(32)),
            name: name,
            redirect_uris: Json(redirect_uris),
        })
        .await
    }

    pub async fn find_by_client_id(client_id: &str) -> laravel::Result<Option<OauthClient>> {
        OauthClient::query()
            .filter(OauthClient::client_id.eq(client_id))
            .first()
            .await
    }

    pub fn allows_redirect(&self, redirect_uri: &str) -> bool {
        self.redirect_uris.0.iter().any(|allowed| allowed == redirect_uri)
    }
}

impl OauthCode {
    /// How long an app has to trade a code for tokens.
    pub const LIFETIME_SECONDS: i64 = 5 * 60;

    /// Makes a code for an approved request. Returns the code itself, which is never stored.
    pub async fn issue(
        client: &OauthClient,
        user_id: u64,
        code_challenge: &str,
        redirect_uri: &str,
    ) -> laravel::Result<String> {
        let code = str::random(48);
        create!(OauthCode {
            oauth_client_id: client.id,
            user_id: user_id,
            code_hash: sha256(&code),
            code_challenge: code_challenge,
            redirect_uri: redirect_uri,
            expires_at: seconds_from_now(Self::LIFETIME_SECONDS),
        })
        .await?;

        Ok(code)
    }

    /// Takes a code for good, so it works once only. `None` when it is unknown or expired.
    pub async fn redeem(code: &str) -> laravel::Result<Option<OauthCode>> {
        let found = OauthCode::query()
            .filter(OauthCode::code_hash.eq(sha256(code)))
            .first()
            .await?;
        let Some(found) = found else {
            return Ok(None);
        };
        let expired = found.expires_at.as_second() < Timestamp::now().as_second();
        // Only the request that deletes the code may use it, so two at once can't both win.
        let deleted = OauthCode::query().filter(OauthCode::id.eq(found.id)).delete().await?;

        Ok((deleted == 1 && !expired).then_some(found))
    }

    /// Whether `verifier` is the PKCE code verifier this code's S256 challenge was made from.
    pub fn verifies(&self, verifier: &str) -> bool {
        let valid_verifier = (43..=128).contains(&verifier.len())
            && verifier
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte));

        valid_verifier && base64_url(&Sha256::digest(verifier.as_bytes())) == self.code_challenge
    }
}

impl OauthGrant {
    pub const ACCESS_PREFIX: &str = "cwh3o_";
    pub const REFRESH_PREFIX: &str = "cwh3r_";
    /// How long an access token works. The app refreshes it before then.
    pub const ACCESS_LIFETIME_SECONDS: i64 = 60 * 60;
    /// A refresh token that goes unused this long stops working, and the app must be approved again.
    pub const REFRESH_LIFETIME_SECONDS: i64 = 30 * 24 * 60 * 60;
    /// `last_used_at` is written at most this often.
    const LAST_USED_EVERY_SECONDS: i64 = 60;

    pub async fn issue(client_id: u64, user_id: u64) -> laravel::Result<IssuedTokens> {
        let tokens = new_tokens();
        create!(OauthGrant {
            oauth_client_id: client_id,
            user_id: user_id,
            access_token_hash: sha256(&tokens.access_token),
            access_expires_at: seconds_from_now(Self::ACCESS_LIFETIME_SECONDS),
            refresh_token_hash: sha256(&tokens.refresh_token),
            refresh_expires_at: seconds_from_now(Self::REFRESH_LIFETIME_SECONDS),
        })
        .await?;

        Ok(tokens)
    }

    /// The grant an access token belongs to, while it hasn't expired.
    pub async fn find_by_access_token(token: &str) -> laravel::Result<Option<OauthGrant>> {
        if !token.starts_with(Self::ACCESS_PREFIX) {
            return Ok(None);
        }
        let found = OauthGrant::query()
            .filter(OauthGrant::access_token_hash.eq(sha256(token)))
            .first()
            .await?;

        Ok(found.filter(|grant| grant.access_expires_at.as_second() > Timestamp::now().as_second()))
    }

    /// Trades a refresh token for new tokens. The old refresh token stops working at once.
    pub async fn exchange_refresh_token(refresh_token: &str, client_id: u64) -> laravel::Result<Option<IssuedTokens>> {
        if !refresh_token.starts_with(Self::REFRESH_PREFIX) {
            return Ok(None);
        }
        let found = OauthGrant::query()
            .filter(OauthGrant::refresh_token_hash.eq(sha256(refresh_token)))
            .filter(OauthGrant::oauth_client_id.eq(client_id))
            .first()
            .await?;
        let Some(grant) = found else {
            return Ok(None);
        };
        if grant.refresh_expires_at.as_second() < Timestamp::now().as_second() {
            grant.delete().await?;
            return Ok(None);
        }
        let tokens = new_tokens();
        let grant = &mut { grant };
        update!(grant {
            access_token_hash: sha256(&tokens.access_token),
            access_expires_at: seconds_from_now(Self::ACCESS_LIFETIME_SECONDS),
            refresh_token_hash: sha256(&tokens.refresh_token),
            refresh_expires_at: seconds_from_now(Self::REFRESH_LIFETIME_SECONDS),
        })
        .await?;

        Ok(Some(tokens))
    }

    /// Notes that the grant was just used, at most once a minute.
    pub async fn mark_used(&mut self) -> laravel::Result<()> {
        let now = Timestamp::now();
        let recently = self
            .last_used_at
            .is_some_and(|used| now.as_second() - used.as_second() < Self::LAST_USED_EVERY_SECONDS);
        if recently {
            return Ok(());
        }
        let grant = self;
        update!(grant {
            last_used_at: Some(now)
        })
        .await?;

        Ok(())
    }
}

fn new_tokens() -> IssuedTokens {
    IssuedTokens {
        access_token: format!("{}{}", OauthGrant::ACCESS_PREFIX, str::random(48)),
        refresh_token: format!("{}{}", OauthGrant::REFRESH_PREFIX, str::random(48)),
    }
}

fn seconds_from_now(seconds: i64) -> Timestamp {
    Timestamp::from_second(Timestamp::now().as_second() + seconds).expect("a time within Jiff's range")
}

/// Base64url without padding, as PKCE's S256 uses.
pub(crate) fn base64_url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut encoded = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let bits = chunk
            .iter()
            .enumerate()
            .fold(0u32, |bits, (index, byte)| bits | u32::from(*byte) << (16 - 8 * index));
        for index in 0..=chunk.len() {
            encoded.push(ALPHABET[(bits >> (18 - 6 * index) & 63) as usize] as char);
        }
    }

    encoded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_url_matches_rfc_7636s_example() {
        // RFC 7636, appendix B.
        let challenge = base64_url(&Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"));
        assert_eq!(challenge, "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        assert_eq!(base64_url(b"f"), "Zg");
        assert_eq!(base64_url(b"fo"), "Zm8");
        assert_eq!(base64_url(b"foo"), "Zm9v");
    }
}
