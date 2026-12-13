use laravel::prelude::*;

use crate::models::{AgentToken, OauthGrant};

/// Who is calling the MCP server, from the `Authorization: Bearer` header.
pub enum Agent {
    /// An Agent Token, which reads one Site.
    Site(AgentToken),
    /// An app the person approved in their browser, which reads every Site.
    Server(OauthGrant),
}

impl Agent {
    pub async fn from_request(request: &Request) -> laravel::Result<Option<Agent>> {
        let Some(token) = request.bearer_token() else {
            return Ok(None);
        };
        if let Some(mut agent_token) = AgentToken::find_by_token(token).await? {
            agent_token.mark_used().await?;
            return Ok(Some(Agent::Site(agent_token)));
        }
        if let Some(mut grant) = OauthGrant::find_by_access_token(token).await? {
            grant.mark_used().await?;
            return Ok(Some(Agent::Server(grant)));
        }

        Ok(None)
    }
}
