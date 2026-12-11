//! Records agent work sessions (a thread going active → inactive) in the DB.

use std::{collections::HashMap, sync::Arc};

use chrono::{Local, NaiveDateTime, TimeZone, Utc};
use t3_core::ThreadSummary;
use t3_db::{Db, models::NewSession};

use crate::state::Change;

pub struct History {
    db: Arc<Db>,
    enabled: bool,
    open: HashMap<(String, String), i32>,
}

impl History {
    pub fn new(db: Arc<Db>, enabled: bool) -> Self {
        if let Err(e) = db.close_dangling_sessions() {
            tracing::warn!("could not close dangling sessions: {e}");
        }
        Self { db, enabled, open: HashMap::new() }
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if !enabled {
            self.close_all();
        }
        self.enabled = enabled;
    }

    pub fn apply(&mut self, change: &Change) {
        if !self.enabled {
            return;
        }
        let res = match change {
            Change::Upserted(prev, cur) => self.on_upsert(prev.as_deref(), cur),
            Change::Removed(t) => self.end(t),
        };
        if let Err(e) = res {
            tracing::warn!("history write failed: {e}");
        }
    }

    fn on_upsert(&mut self, prev: Option<&ThreadSummary>, cur: &ThreadSummary) -> t3_db::Result<()> {
        let was = prev.is_some_and(|p| p.activity.is_active());
        let is = cur.activity.is_active();
        let key = (cur.environment_id.clone(), cur.thread_id.clone());
        match (was || self.open.contains_key(&key), is) {
            (false, true) => {
                let started = cur.since.unwrap_or_else(Utc::now).naive_utc();
                let id = self.db.start_session(&NewSession {
                    environment_id: &cur.environment_id,
                    thread_id: &cur.thread_id,
                    project_name: cur.project.as_deref(),
                    thread_title: cur.title.as_deref(),
                    provider: cur.provider.as_deref(),
                    model: cur.model.as_deref(),
                    last_status: cur.activity.as_str(),
                    started_at: started,
                })?;
                self.open.insert(key, id);
            }
            (true, true) => {
                if let Some(id) = self.open.get(&key) {
                    self.db.update_session_status(*id, cur.activity.as_str())?;
                }
            }
            (true, false) => self.end(cur)?,
            (false, false) => {}
        }
        Ok(())
    }

    fn end(&mut self, t: &ThreadSummary) -> t3_db::Result<()> {
        if let Some(id) = self.open.remove(&(t.environment_id.clone(), t.thread_id.clone())) {
            self.db.end_session(id, t.activity.as_str())?;
        }
        Ok(())
    }

    pub fn close_all(&mut self) {
        for (_, id) in self.open.drain() {
            let _ = self.db.end_session(id, "idle");
        }
    }

    pub fn seconds_today(&self) -> i64 {
        let midnight = Local::now().date_naive().and_hms_opt(0, 0, 0).expect("valid time");
        let since: NaiveDateTime = Local
            .from_local_datetime(&midnight)
            .single()
            .map(|d| d.with_timezone(&Utc).naive_utc())
            .unwrap_or(midnight);
        self.db.total_seconds_since(since).unwrap_or(0)
    }

    /// Agent time over the last seven days.
    pub fn seconds_week(&self) -> i64 {
        let since = (Utc::now() - chrono::Duration::days(7)).naive_utc();
        self.db.total_seconds_since(since).unwrap_or(0)
    }

    pub fn prune(&self, retention_days: u32) {
        if retention_days == 0 {
            return;
        }
        let cutoff = (Utc::now() - chrono::Duration::days(retention_days as i64)).naive_utc();
        match self.db.prune_sessions_older_than(cutoff) {
            Ok(n) if n > 0 => tracing::info!("pruned {n} old sessions"),
            Err(e) => tracing::warn!("prune failed: {e}"),
            _ => {}
        }
    }
}
