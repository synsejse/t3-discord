//! `orchestration.subscribeShell` stream model and the "what is the agent
//! doing" derivation (port of `packages/shared/src/agentAwareness.ts`).
//! See protocol doc §4.3–§5.

use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use t3_core::{ActivityKind, ThreadSummary};

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Lineage {
    pub parent_thread_id: Option<String>,
    pub relationship_to_parent: Option<String>,
    pub side_chat: Option<bool>,
    pub workflow_step: Option<bool>,
}

impl Lineage {
    pub fn is_listed(&self) -> bool {
        self.relationship_to_parent.as_deref() != Some("subagent")
            && self.side_chat != Some(true)
            && self.workflow_step != Some(true)
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelSelection {
    pub instance_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct PendingRequest {
    pub kind: Option<String>,
    pub user_only: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct BackgroundTask {
    pub kind: Option<String>,
    pub task_id: Option<String>,
    pub awaited: Option<bool>,
    pub needs_user_action: Option<bool>,
}

/// The subset of `OrchestrationV2ThreadShell` presence needs. Unknown fields are ignored.
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ThreadShell {
    pub id: String,
    pub project_id: Option<String>,
    pub title: Option<String>,
    pub provider_instance_id: Option<String>,
    pub model_selection: ModelSelection,
    pub branch: Option<String>,
    pub lineage: Lineage,
    pub delegated_from: Option<Value>,
    pub status: Option<String>,
    pub activity_run_status: Option<String>,
    pub activity_run_started_at: Option<DateTime<Utc>>,
    pub latest_run_started_at: Option<DateTime<Utc>>,
    pub latest_run_completed_at: Option<DateTime<Utc>>,
    pub latest_run_stop_requested: Option<bool>,
    pub latest_run_background_wake: Option<bool>,
    pub pending_runtime_request: Option<PendingRequest>,
    pub pending_background_tasks: Vec<BackgroundTask>,
    pub settled_override: Option<String>,
    pub updated_at: Option<DateTime<Utc>>,
    pub archived_at: Option<DateTime<Utc>>,
    pub deleted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct ProjectShell {
    pub id: String,
    pub title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Starting,
    Running,
    WaitingForApproval,
    WaitingForInput,
    Completed,
    Failed,
}

impl Phase {
    pub fn activity(self) -> ActivityKind {
        match self {
            Phase::Starting | Phase::Running => ActivityKind::Working,
            Phase::WaitingForApproval => ActivityKind::WaitingForApproval,
            Phase::WaitingForInput => ActivityKind::WaitingForInput,
            Phase::Completed => ActivityKind::Idle,
            Phase::Failed => ActivityKind::Error,
        }
    }
}

fn holds_completion(tasks: &[BackgroundTask]) -> bool {
    tasks.iter().any(|t| {
        t.awaited == Some(true) || matches!(t.kind.as_deref(), Some("subagent" | "background_task"))
    })
}

fn monitor_wake(t: &ThreadShell) -> bool {
    t.latest_run_background_wake == Some(true)
        && t.pending_background_tasks.iter().any(|task| {
            task.kind.as_deref() == Some("monitor")
                && !task.task_id.as_deref().unwrap_or("").starts_with("pull-request-watch:")
        })
}

/// `projectThreadAwarenessV2` without subagent propagation (see [`ShellState`]).
pub fn phase(t: &ThreadShell) -> Option<Phase> {
    if !t.lineage.is_listed() {
        return None;
    }
    let req_kind = t.pending_runtime_request.as_ref().and_then(|r| r.kind.as_deref());
    let run = t.activity_run_status.as_deref().or(t.status.as_deref());
    let p = if req_kind == Some("user_input") {
        Phase::WaitingForInput
    } else if t.pending_runtime_request.is_some() && req_kind != Some("auth_refresh") {
        Phase::WaitingForApproval
    } else if t.pending_background_tasks.iter().any(|x| x.needs_user_action == Some(true)) {
        Phase::WaitingForInput
    } else {
        match run {
            Some("preparing" | "starting") => Phase::Starting,
            Some("running" | "waiting") => Phase::Running,
            Some("completed") => {
                if holds_completion(&t.pending_background_tasks) || monitor_wake(t) {
                    Phase::Running
                } else {
                    Phase::Completed
                }
            }
            Some("failed") => Phase::Failed,
            _ => return None,
        }
    };
    if p == Phase::Completed && t.latest_run_stop_requested == Some(true) {
        return None;
    }
    if t.delegated_from.as_ref().is_some_and(|v| !v.is_null()) && matches!(p, Phase::Completed | Phase::Failed) {
        return None;
    }
    if t.settled_override.as_deref() == Some("settled")
        && (matches!(p, Phase::Completed | Phase::Failed) || (p == Phase::Running && run == Some("completed")))
        && !holds_completion(&t.pending_background_tasks)
    {
        return None;
    }
    Some(p)
}

/// Phase a subagent / side chat pushes onto its parent when it waits on the user.
fn child_wait(c: &ThreadShell) -> Option<Phase> {
    if c.lineage.is_listed() {
        return None;
    }
    if let Some(r) = &c.pending_runtime_request {
        let kind = r.kind.as_deref();
        if kind != Some("auth_refresh")
            && (kind != Some("user_input") || r.user_only == Some(true))
            && c.activity_run_status.is_some()
        {
            return Some(if kind == Some("user_input") {
                Phase::WaitingForInput
            } else {
                Phase::WaitingForApproval
            });
        }
    }
    c.pending_background_tasks
        .iter()
        .any(|t| t.needs_user_action == Some(true))
        .then_some(Phase::WaitingForInput)
}

#[derive(Debug, Clone, Default)]
struct ProviderEntry {
    name: String,
    driver: Option<String>,
    /// slug → model name
    models: HashMap<String, String>,
}

/// Provider, driver and model names for one thread.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadNames {
    pub provider: Option<String>,
    pub driver: Option<String>,
    pub model: Option<String>,
}

/// Model/provider display names from `server.getConfig`.
#[derive(Debug, Clone, Default)]
pub struct ProviderCatalog {
    /// instanceId → provider entry
    providers: HashMap<String, ProviderEntry>,
}

impl ProviderCatalog {
    pub fn from_server_config(config: &Value) -> Self {
        let mut providers = HashMap::new();
        for p in config["providers"].as_array().into_iter().flatten() {
            let Some(id) = p["instanceId"].as_str() else { continue };
            let name = p["displayName"]
                .as_str()
                .or_else(|| p["driver"].as_str())
                .unwrap_or(id)
                .to_string();
            let models = p["models"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    let slug = m["slug"].as_str()?;
                    let name = m["name"].as_str().unwrap_or(slug);
                    Some((slug.to_string(), name.to_string()))
                })
                .collect();
            let driver = p["driver"].as_str().map(str::to_string);
            providers.insert(id.to_string(), ProviderEntry { name, driver, models });
        }
        Self { providers }
    }

    fn names(&self, t: &ThreadShell) -> ThreadNames {
        let instance = t
            .model_selection
            .instance_id
            .as_deref()
            .or(t.provider_instance_id.as_deref())
            .or(t.model_selection.provider.as_deref());
        let slug = t.model_selection.model.clone();
        match instance.and_then(|i| self.providers.get(i)) {
            Some(entry) => ThreadNames {
                provider: Some(entry.name.clone()),
                driver: entry.driver.clone(),
                model: slug.map(|s| entry.models.get(&s).cloned().unwrap_or(s)),
            },
            None => ThreadNames {
                provider: instance.map(str::to_string),
                driver: t.model_selection.provider.clone().or_else(|| instance.map(str::to_string)),
                model: slug,
            },
        }
    }
}

/// Client-side mirror of the shell stream for one environment.
#[derive(Default)]
pub struct ShellState {
    threads: HashMap<String, ThreadShell>,
    projects: HashMap<String, ProjectShell>,
    pub synchronized: bool,
    pub last_sequence: Option<u64>,
}

/// What a stream item did.
#[derive(Debug, PartialEq, Eq)]
pub enum Applied {
    Changed,
    Unchanged,
    /// Server cannot resume; resubscribe without `afterSequence`.
    SnapshotRequired,
}

impl ShellState {
    fn bump(&mut self, item: &Value) {
        if let Some(s) = item["sequence"].as_u64() {
            self.last_sequence = Some(self.last_sequence.map_or(s, |c| c.max(s)));
        }
    }

    pub fn apply(&mut self, item: &Value) -> Applied {
        match item["kind"].as_str().unwrap_or("") {
            "snapshot" => {
                let snap = &item["snapshot"];
                let authoritative = item.get("resolvedRepositoryIdentityRoots").is_none();
                if authoritative {
                    self.threads.clear();
                    self.projects.clear();
                }
                for t in snap["threads"].as_array().into_iter().flatten() {
                    match serde_json::from_value::<ThreadShell>(t.clone()) {
                        Ok(t) => {
                            self.threads.insert(t.id.clone(), t);
                        }
                        Err(e) => tracing::debug!("skipping undecodable thread: {e}"),
                    }
                }
                for p in snap["projects"].as_array().into_iter().flatten() {
                    if let Ok(p) = serde_json::from_value::<ProjectShell>(p.clone()) {
                        self.projects.insert(p.id.clone(), p);
                    }
                }
                if let Some(s) = snap["snapshotSequence"].as_u64() {
                    self.last_sequence = Some(s);
                }
                Applied::Changed
            }
            "synchronized" => {
                self.synchronized = true;
                if let Some(s) = item["throughSequence"].as_u64() {
                    self.last_sequence = Some(s);
                }
                Applied::Changed
            }
            "snapshot-required" => Applied::SnapshotRequired,
            "cursor" => {
                self.bump(item);
                Applied::Unchanged
            }
            "project.updated" => {
                self.bump(item);
                match serde_json::from_value::<ProjectShell>(item["project"].clone()) {
                    Ok(p) => {
                        self.projects.insert(p.id.clone(), p);
                        Applied::Changed
                    }
                    Err(_) => Applied::Unchanged,
                }
            }
            "project.removed" => {
                self.bump(item);
                if let Some(id) = item["projectId"].as_str() {
                    self.projects.remove(id);
                }
                Applied::Changed
            }
            "thread.updated" => {
                self.bump(item);
                match serde_json::from_value::<ThreadShell>(item["thread"].clone()) {
                    Ok(t) if item["location"] == "archive" => {
                        self.threads.remove(&t.id);
                        Applied::Changed
                    }
                    Ok(t) => {
                        self.threads.insert(t.id.clone(), t);
                        Applied::Changed
                    }
                    Err(e) => {
                        tracing::debug!("undecodable thread.updated: {e}");
                        Applied::Unchanged
                    }
                }
            }
            "thread.removed" => {
                self.bump(item);
                if let Some(id) = item["threadId"].as_str() {
                    self.threads.remove(id);
                }
                Applied::Changed
            }
            other => {
                // thread.patched only arrives with acceptShellDeltas, which we never request.
                tracing::trace!("ignoring shell item kind {other:?}");
                self.bump(item);
                Applied::Unchanged
            }
        }
    }

    /// Threads worth showing: anything with a phase, plus recently finished ones.
    pub fn summaries(
        &self,
        environment_id: &str,
        environment_name: Option<&str>,
        catalog: &ProviderCatalog,
        now: DateTime<Utc>,
        recent_window: chrono::Duration,
    ) -> Vec<ThreadSummary> {
        // Children that wait on the user make their parent "waiting".
        let mut parent_wait: HashMap<&str, Phase> = HashMap::new();
        for c in self.threads.values() {
            if let (Some(p), Some(parent)) = (child_wait(c), c.lineage.parent_thread_id.as_deref()) {
                let e = parent_wait.entry(parent).or_insert(p);
                if p == Phase::WaitingForApproval {
                    *e = p;
                }
            }
        }

        self.threads
            .values()
            .filter(|t| t.deleted_at.is_none() && t.archived_at.is_none() && t.lineage.is_listed())
            .filter_map(|t| {
                let own = phase(t);
                let ph = match (own, parent_wait.get(t.id.as_str())) {
                    (Some(Phase::WaitingForApproval | Phase::WaitingForInput), _) => own,
                    (_, Some(w)) => Some(*w),
                    _ => own,
                }?;
                let updated = t.updated_at;
                if matches!(ph, Phase::Completed | Phase::Failed)
                    && updated.is_none_or(|u| now - u > recent_window)
                {
                    return None;
                }
                let ThreadNames { provider, driver, model } = catalog.names(t);
                let since = match ph {
                    Phase::Completed | Phase::Failed => t.latest_run_completed_at.or(updated),
                    _ => t.activity_run_started_at.or(t.latest_run_started_at),
                };
                Some(ThreadSummary {
                    environment_id: environment_id.to_string(),
                    environment_name: environment_name.map(str::to_string),
                    thread_id: t.id.clone(),
                    title: t.title.clone().filter(|s| !s.trim().is_empty()),
                    project: t
                        .project_id
                        .as_deref()
                        .and_then(|p| self.projects.get(p))
                        .and_then(|p| p.title.clone()),
                    branch: t.branch.clone(),
                    provider,
                    driver,
                    model,
                    activity: ph.activity(),
                    since,
                    updated_at: updated,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn thread(extra: Value) -> Value {
        let mut base = json!({
            "id": "t1", "projectId": "p1", "title": "Fix it",
            "providerInstanceId": "codex", "modelSelection": {"instanceId": "codex", "model": "gpt-5-codex"},
            "lineage": {"parentThreadId": null, "relationshipToParent": null, "rootThreadId": "t1"},
            "status": "idle", "pendingRuntimeRequest": null, "updatedAt": "2026-12-11T10:00:00Z",
            "archivedAt": null, "deletedAt": null, "settledOverride": null, "someNewField": 42
        });
        for (k, v) in extra.as_object().unwrap() {
            base[k] = v.clone();
        }
        base
    }

    #[test]
    fn phases() {
        let t = |v| serde_json::from_value::<ThreadShell>(thread(v)).unwrap();
        assert_eq!(phase(&t(json!({}))), None);
        assert_eq!(phase(&t(json!({"status": "running"}))), Some(Phase::Running));
        assert_eq!(phase(&t(json!({"status": "completed", "activityRunStatus": "starting"}))), Some(Phase::Starting));
        assert_eq!(
            phase(&t(json!({"status": "running", "pendingRuntimeRequest": {"id": "r", "kind": "permission"}}))),
            Some(Phase::WaitingForApproval)
        );
        assert_eq!(
            phase(&t(json!({"pendingRuntimeRequest": {"id": "r", "kind": "user_input"}}))),
            Some(Phase::WaitingForInput)
        );
        assert_eq!(phase(&t(json!({"status": "completed", "settledOverride": "settled"}))), None);
        assert_eq!(
            phase(&t(json!({"status": "running", "lineage": {"relationshipToParent": "subagent", "rootThreadId": "x"}}))),
            None
        );
    }

    #[test]
    fn stream_to_summaries() {
        let mut s = ShellState::default();
        let snap = json!({"kind": "snapshot", "snapshot": {
            "snapshotSequence": 5,
            "threads": [thread(json!({"status": "running", "activityRunStatus": "running",
                                      "activityRunStartedAt": "2026-12-11T09:58:00Z"}))],
            "projects": [{"id": "p1", "title": "t3-discord"}]
        }});
        assert_eq!(s.apply(&snap), Applied::Changed);
        s.apply(&json!({"kind": "synchronized", "throughSequence": 6}));
        assert!(s.synchronized);
        let catalog = ProviderCatalog::from_server_config(&json!({"providers": [
            {"instanceId": "codex", "driver": "codex", "displayName": "Codex",
             "models": [{"slug": "gpt-5-codex", "name": "GPT-5 Codex"}]}
        ]}));
        let now = "2026-12-11T10:00:00Z".parse().unwrap();
        let out = s.summaries("env", Some("desk"), &catalog, now, chrono::Duration::hours(6));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].project.as_deref(), Some("t3-discord"));
        assert_eq!(out[0].model.as_deref(), Some("GPT-5 Codex"));
        assert_eq!(out[0].provider.as_deref(), Some("Codex"));
        assert_eq!(out[0].activity, ActivityKind::Working);

        // archive removes
        s.apply(&json!({"kind": "thread.updated", "sequence": 7, "location": "archive", "thread": thread(json!({}))}));
        assert!(s.summaries("env", None, &catalog, now, chrono::Duration::hours(6)).is_empty());
        assert_eq!(s.last_sequence, Some(7));
    }

    #[test]
    fn subagent_wait_propagates() {
        let mut s = ShellState::default();
        let child = thread(json!({"id": "c1", "status": "running", "activityRunStatus": "running",
            "lineage": {"parentThreadId": "t1", "relationshipToParent": "subagent", "rootThreadId": "t1"},
            "pendingRuntimeRequest": {"id": "r", "kind": "permission"}}));
        s.apply(&json!({"kind": "snapshot", "snapshot": {"threads": [thread(json!({"status": "running"})), child], "projects": []}}));
        let now = "2026-12-11T10:00:00Z".parse().unwrap();
        let out = s.summaries("env", None, &ProviderCatalog::default(), now, chrono::Duration::hours(6));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].activity, ActivityKind::WaitingForApproval);
    }
}
