use laravel::auth::RequestGuard;
use laravel::container::singleton;
use laravel::prelude::*;

use crate::models::AgentToken;

/// Logs in an Agent Token from the `Authorization: Bearer` header, for the MCP server.
#[singleton]
pub struct AgentTokens;

impl RequestGuard for AgentTokens {
    type User = AgentToken;

    async fn user(&self, request: &Request) -> laravel::Result<Option<AgentToken>> {
        let Some(token) = request.bearer_token() else {
            return Ok(None);
        };
        let Some(mut agent_token) = AgentToken::find_by_token(token).await? else {
            return Ok(None);
        };
        agent_token.mark_used().await?;

        Ok(Some(agent_token))
    }
}
