//! In-memory view of every thread across watched environments.

use std::collections::HashMap;

use t3_core::ThreadSummary;

type Key = (String, String);

#[derive(Default)]
pub struct ThreadStore {
    threads: HashMap<Key, ThreadSummary>,
}

#[allow(clippy::large_enum_variant)]
pub enum Change {
    /// (previous, current)
    Upserted(Option<Box<ThreadSummary>>, Box<ThreadSummary>),
    Removed(ThreadSummary),
}

impl ThreadStore {
    fn key(t: &ThreadSummary) -> Key {
        (t.environment_id.clone(), t.thread_id.clone())
    }

    pub fn upsert(&mut self, t: ThreadSummary) -> Option<Change> {
        let prev = self.threads.insert(Self::key(&t), t.clone());
        (prev.as_ref() != Some(&t)).then(|| Change::Upserted(prev.map(Box::new), Box::new(t)))
    }

    pub fn remove(&mut self, env: &str, thread: &str) -> Option<Change> {
        self.threads
            .remove(&(env.to_string(), thread.to_string()))
            .map(Change::Removed)
    }

    /// Replace all threads of one environment.
    pub fn replace_environment(&mut self, env: &str, threads: Vec<ThreadSummary>) -> Vec<Change> {
        let mut changes = Vec::new();
        let incoming: std::collections::HashSet<Key> = threads.iter().map(Self::key).collect();
        let stale: Vec<Key> = self
            .threads
            .keys()
            .filter(|k| k.0 == env && !incoming.contains(*k))
            .cloned()
            .collect();
        for k in stale {
            if let Some(c) = self.remove(&k.0, &k.1) {
                changes.push(c);
            }
        }
        for t in threads {
            if let Some(c) = self.upsert(t) {
                changes.push(c);
            }
        }
        changes
    }

    pub fn clear_environment(&mut self, env: &str) -> Vec<Change> {
        self.replace_environment(env, Vec::new())
    }

    pub fn clear(&mut self) -> Vec<Change> {
        self.threads.drain().map(|(_, t)| Change::Removed(t)).collect()
    }

    /// Threads sorted: active first, then most recently updated.
    pub fn sorted(&self) -> Vec<ThreadSummary> {
        let mut v: Vec<_> = self.threads.values().cloned().collect();
        v.sort_by(|a, b| {
            b.activity
                .is_active()
                .cmp(&a.activity.is_active())
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        v
    }
}
