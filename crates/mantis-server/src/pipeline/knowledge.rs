//! `rebuild_knowledge`: regenerate the static knowledge base from the index.
//! User-edited docs (`generated_by = 'user'`) are never overwritten.

use super::read_readme;
use crate::{events, repo_access, state::AppState};
use mantis_core::{MantisError, ProgressEvent, Result};
use mantis_db::knowledge::NewKnowledgeDoc;
use mantis_intel::CodeGraph;
use uuid::Uuid;

pub async fn rebuild(state: &AppState, repo_id: Uuid) -> Result<usize> {
    let repo = state.db.get_repo(repo_id).await?;
    let sha = repo
        .last_indexed_sha
        .clone()
        .ok_or_else(|| MantisError::Invalid("repository is not indexed yet".into()))?;
    let git = repo_access::open_repo(state, &repo)?;
    let files = state.db.load_parsed_files(repo_id).await?;
    let s = sha.clone();
    let docs = tokio::task::spawn_blocking(move || -> Result<_> {
        let graph = CodeGraph::build(&files);
        let instructions = mantis_intel::discover_instruction_files(&git, &s)?;
        let readme = read_readme(&git, &s);
        Ok(mantis_intel::generate_static(&graph, &files, &instructions, readme.as_deref()))
    })
    .await
    .map_err(|e| MantisError::Internal(format!("knowledge task: {e}")))??;

    let mut keep = Vec::with_capacity(docs.len());
    for d in &docs {
        keep.push(d.slug.clone());
        state
            .db
            .upsert_knowledge(
                repo_id,
                &NewKnowledgeDoc {
                    slug: d.slug.clone(),
                    kind: d.kind.as_str().to_string(),
                    title: d.title.clone(),
                    content: d.content.clone(),
                    generated_by: "static".into(),
                    source_sha: Some(sha.clone()),
                },
                None,
                false,
            )
            .await?;
    }
    state.db.prune_knowledge(repo_id, &keep).await?;
    let ev = ProgressEvent::Stage { stage: "knowledge".into(), message: format!("Knowledge base rebuilt ({} docs)", docs.len()) };
    state.events.publish(&events::index_channel(repo_id), Some(repo.org_id), "knowledge", repo_id, &ev).await;
    Ok(docs.len())
}
