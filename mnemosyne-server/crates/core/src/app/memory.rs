use serde_json::{Value, json};
use uuid::Uuid;

use super::App;
use crate::domain::entities::{AgentMemory, iso_format, now};
use crate::domain::org_scope::{is_allowed, is_unrestricted};
use crate::domain::text::strip;
use crate::error::{AppError, AppResult};
use crate::ports::MemoryFilter;

const DEFAULT_KIND: &str = "note";

/// What a memory is about.
#[derive(Debug, Clone, Copy)]
pub enum MemoryOwner<'a> {
    /// A repository's full name.
    Repository(&'a str),
    Organization(&'a str),
}

#[derive(Debug, Clone, Copy)]
pub struct NewMemory<'a> {
    pub content: &'a str,
    pub kind: &'a str,
    pub author: &'a str,
}

impl App {
    pub async fn remember(&self, owner: MemoryOwner<'_>, new: NewMemory<'_>) -> AppResult<Value> {
        let (repository_id, organization) = match owner {
            MemoryOwner::Repository(name) => (Some(self.indexed_by_name(name).await?.id), None),
            MemoryOwner::Organization(login) => {
                accessible(login)?;
                (None, Some(login.to_owned()))
            }
        };
        let kind = strip(new.kind);
        let memory = AgentMemory {
            id: Uuid::new_v4(),
            content: strip(new.content).to_owned(),
            kind: if kind.is_empty() { DEFAULT_KIND } else { kind }.to_owned(),
            author: new.author.to_owned(),
            created_at: now(),
            repository_id,
            organization,
        };
        self.ports.memories.save(&memory).await?;
        Ok(view(&memory))
    }

    /// Memories of a repository or organization, newest first.
    pub async fn recall(
        &self,
        owner: MemoryOwner<'_>,
        filter: MemoryFilter<'_>,
    ) -> AppResult<Value> {
        let memories = &self.ports.memories;
        match owner {
            MemoryOwner::Repository(name) => {
                let repository = self.indexed_by_name(name).await?;
                let found = memories.list_for_repository(repository.id, filter).await?;
                Ok(json!({ "full_name": repository.full_name, "memories": views(&found) }))
            }
            MemoryOwner::Organization(login) => {
                accessible(login)?;
                let found = memories.list_for_organization(login, filter).await?;
                Ok(json!({ "organization": login, "memories": views(&found) }))
            }
        }
    }

    /// Delete a memory. One the caller may not access is reported like an unknown one.
    pub async fn forget(&self, id: Uuid) -> AppResult<bool> {
        let Some(memory) = self.ports.memories.get(id).await? else { return Ok(false) };
        if !self.may_access(&memory).await? {
            return Ok(false);
        }
        Ok(self.ports.memories.delete(id).await?)
    }

    async fn may_access(&self, memory: &AgentMemory) -> AppResult<bool> {
        if let Some(id) = memory.repository_id {
            return Ok(self.ports.repositories.get(id).await?.is_some());
        }
        Ok(memory.organization.as_deref().map_or_else(is_unrestricted, is_allowed))
    }
}

fn accessible(organization: &str) -> AppResult<()> {
    if is_allowed(organization) {
        return Ok(());
    }
    Err(AppError::UnknownResource(format!("organization '{organization}' is not accessible")))
}

fn views(memories: &[AgentMemory]) -> Vec<Value> {
    memories.iter().map(view).collect()
}

fn view(memory: &AgentMemory) -> Value {
    json!({
        "id": memory.id,
        "content": memory.content,
        "kind": memory.kind,
        "author": memory.author,
        "created_at": iso_format(memory.created_at),
        "repository_id": memory.repository_id,
        "organization": memory.organization,
    })
}
