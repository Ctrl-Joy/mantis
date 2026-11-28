//! Builds the task DAG from each enabled agent's [`TaskSpec`]s.

use crate::agents::{Agent, TaskSpec};
use crate::orchestrator::workspace::ReviewWorkspace;
use mantis_core::{AgentKind, AgentTask, TaskId};
use std::collections::HashMap;
use std::sync::Arc;

pub fn plan(ws: &ReviewWorkspace, agents: &[Arc<dyn Agent>]) -> Vec<AgentTask> {
    let mut planned: Vec<(AgentKind, TaskSpec, AgentTask)> = vec![];
    for a in agents {
        for spec in a.plan(ws) {
            let task = AgentTask {
                id: TaskId::new(),
                agent: a.kind(),
                scope: spec.scope.clone(),
                objective: spec.objective.clone(),
                depends_on: vec![],
                priority: spec.priority,
                attempt: 0,
            };
            planned.push((a.kind(), spec, task));
        }
    }
    let by_key: HashMap<String, TaskId> = planned.iter().map(|(_, s, t)| (s.key.clone(), t.id)).collect();
    let by_agent: HashMap<AgentKind, Vec<TaskId>> = planned.iter().fold(HashMap::new(), |mut m, (k, _, t)| {
        m.entry(*k).or_default().push(t.id);
        m
    });
    let mut out: Vec<AgentTask> = planned
        .iter()
        .map(|(_, spec, t)| {
            let mut t = t.clone();
            for a in &spec.depends_on_agents {
                for id in by_agent.get(a).into_iter().flatten() {
                    if *id != t.id && !t.depends_on.contains(id) {
                        t.depends_on.push(*id);
                    }
                }
            }
            for k in &spec.depends_on_keys {
                if let Some(id) = by_key.get(k) {
                    if *id != t.id && !t.depends_on.contains(id) {
                        t.depends_on.push(*id);
                    }
                }
            }
            t
        })
        .collect();
    out.sort_by_key(|t| std::cmp::Reverse(t.priority));
    out
}
