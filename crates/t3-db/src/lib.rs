//! Diesel/SQLite persistence for t3-discord.
//!
//! The database is small and accessed from a single service process, so we use
//! one `SqliteConnection` behind a mutex. Callers in async code should run
//! queries through `tokio::task::spawn_blocking` (see `t3-service`).

pub mod models;
pub mod schema;

use std::{path::Path, sync::Mutex};

use chrono::{NaiveDateTime, Utc};
use diesel::{connection::SimpleConnection, prelude::*, sqlite::SqliteConnection};
use diesel_migrations::{EmbeddedMigrations, MigrationHarness, embed_migrations};

use models::*;

pub const MIGRATIONS: EmbeddedMigrations = embed_migrations!("migrations");

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database connection error: {0}")]
    Connection(#[from] diesel::ConnectionError),
    #[error("database query error: {0}")]
    Query(#[from] diesel::result::Error),
    #[error("migration error: {0}")]
    Migration(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, DbError>;

pub struct Db {
    conn: Mutex<SqliteConnection>,
}

fn now() -> NaiveDateTime {
    Utc::now().naive_utc()
}

impl Db {
    /// Open (creating if needed) the database at `path` and run pending migrations.
    /// The file is restricted to the current user because it stores credentials.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut conn = SqliteConnection::establish(&path.to_string_lossy())?;
        restrict_permissions(path)?;
        Self::init(&mut conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// In-memory database (tests).
    pub fn open_in_memory() -> Result<Self> {
        let mut conn = SqliteConnection::establish(":memory:")?;
        Self::init(&mut conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn init(conn: &mut SqliteConnection) -> Result<()> {
        conn.batch_execute(
            "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;",
        )?;
        conn.run_pending_migrations(MIGRATIONS)
            .map_err(|e| DbError::Migration(e.to_string()))?;
        Ok(())
    }

    fn with<T>(&self, f: impl FnOnce(&mut SqliteConnection) -> QueryResult<T>) -> Result<T> {
        let mut guard = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        Ok(f(&mut guard)?)
    }

    // ---------------------------------------------------------------- accounts

    pub fn active_account(&self) -> Result<Option<Account>> {
        use schema::accounts::dsl::*;
        self.with(|c| {
            accounts
                .filter(is_active.eq(true))
                .order(updated_at.desc())
                .select(Account::as_select())
                .first(c)
                .optional()
        })
    }

    /// Insert or update an account by `user_id` and make it the only active one.
    pub fn upsert_active_account(
        &self,
        user: &str,
        name: Option<&str>,
        mail: Option<&str>,
        credentials: &str,
    ) -> Result<Account> {
        use schema::accounts::dsl::*;
        self.with(|c| {
            c.transaction(|c| {
                diesel::update(accounts).set(is_active.eq(false)).execute(c)?;
                let row = UpsertAccount {
                    user_id: user,
                    display_name: name,
                    email: mail,
                    credentials_json: credentials,
                    is_active: true,
                    updated_at: now(),
                };
                diesel::insert_into(accounts)
                    .values(&row)
                    .on_conflict(user_id)
                    .do_update()
                    .set(&row)
                    .returning(Account::as_returning())
                    .get_result(c)
            })
        })
    }

    pub fn update_credentials(&self, account: i32, credentials: &str) -> Result<()> {
        use schema::accounts::dsl::*;
        self.with(|c| {
            diesel::update(accounts.find(account))
                .set((credentials_json.eq(credentials), updated_at.eq(now())))
                .execute(c)
                .map(drop)
        })
    }

    /// Sign out: delete the account (cascades to its environments).
    pub fn delete_account(&self, account: i32) -> Result<()> {
        use schema::accounts::dsl::*;
        self.with(|c| diesel::delete(accounts.find(account)).execute(c).map(drop))
    }

    // ------------------------------------------------------------ environments

    pub fn upsert_environment(&self, account: i32, env_id: &str, env_name: &str, metadata: &str) -> Result<()> {
        use schema::environments::dsl::*;
        let row = UpsertEnvironment {
            id: env_id,
            account_id: account,
            name: env_name,
            metadata_json: metadata,
            last_seen_at: now(),
        };
        self.with(|c| {
            diesel::insert_into(environments)
                .values(&row)
                .on_conflict(id)
                .do_update()
                .set(&row)
                .execute(c)
                .map(drop)
        })
    }

    pub fn environments(&self, account: i32) -> Result<Vec<Environment>> {
        use schema::environments::dsl::*;
        self.with(|c| {
            environments
                .filter(account_id.eq(account))
                .order(name.asc())
                .select(Environment::as_select())
                .load(c)
        })
    }

    // ---------------------------------------------------------------- sessions

    /// Start a history row for a thread turn. Returns its id.
    pub fn start_session(&self, new: &NewSession<'_>) -> Result<i32> {
        use schema::sessions::dsl::*;
        self.with(|c| diesel::insert_into(sessions).values(new).returning(id).get_result(c))
    }

    pub fn update_session_status(&self, session: i32, status: &str) -> Result<()> {
        use schema::sessions::dsl::*;
        self.with(|c| {
            diesel::update(sessions.find(session))
                .set(last_status.eq(status))
                .execute(c)
                .map(drop)
        })
    }

    pub fn end_session(&self, session: i32, status: &str) -> Result<()> {
        use schema::sessions::dsl::*;
        self.with(|c| {
            diesel::update(sessions.find(session))
                .set((last_status.eq(status), ended_at.eq(Some(now()))))
                .execute(c)
                .map(drop)
        })
    }

    /// Close sessions left open by a crash / unclean shutdown.
    pub fn close_dangling_sessions(&self) -> Result<usize> {
        use schema::sessions::dsl::*;
        self.with(|c| {
            diesel::update(sessions.filter(ended_at.is_null()))
                .set(ended_at.eq(Some(now())))
                .execute(c)
        })
    }

    pub fn recent_sessions(&self, limit: i64) -> Result<Vec<Session>> {
        use schema::sessions::dsl::*;
        self.with(|c| {
            sessions
                .order(started_at.desc())
                .limit(limit)
                .select(Session::as_select())
                .load(c)
        })
    }

    /// Total seconds of agent work recorded since `since`.
    pub fn total_seconds_since(&self, since: NaiveDateTime) -> Result<i64> {
        let rows = {
            use schema::sessions::dsl::*;
            self.with(|c| {
                sessions
                    .filter(started_at.ge(since))
                    .select((started_at, ended_at))
                    .load::<(NaiveDateTime, Option<NaiveDateTime>)>(c)
            })?
        };
        let now = now();
        Ok(rows
            .into_iter()
            .map(|(s, e)| (e.unwrap_or(now) - s).num_seconds().max(0))
            .sum())
    }

    pub fn prune_sessions_older_than(&self, cutoff: NaiveDateTime) -> Result<usize> {
        use schema::sessions::dsl::*;
        self.with(|c| diesel::delete(sessions.filter(started_at.lt(cutoff))).execute(c))
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn restrict_permissions(_: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_lifecycle() {
        let db = Db::open_in_memory().unwrap();
        assert!(db.active_account().unwrap().is_none());
        let a = db.upsert_active_account("u1", Some("Me"), None, "{}").unwrap();
        db.upsert_environment(a.id, "env1", "Laptop", "{}").unwrap();
        assert_eq!(db.environments(a.id).unwrap().len(), 1);
        let b = db.upsert_active_account("u1", Some("Me2"), None, "{\"x\":1}").unwrap();
        assert_eq!(a.id, b.id);
        assert_eq!(db.active_account().unwrap().unwrap().display_name.as_deref(), Some("Me2"));
        db.delete_account(a.id).unwrap();
        assert!(db.active_account().unwrap().is_none());
        assert!(db.environments(a.id).unwrap().is_empty());
    }

    #[test]
    fn sessions() {
        let db = Db::open_in_memory().unwrap();
        let id = db
            .start_session(&NewSession {
                environment_id: "e",
                thread_id: "t",
                project_name: Some("p"),
                thread_title: None,
                provider: None,
                model: None,
                last_status: "working",
                started_at: now() - chrono::Duration::seconds(30),
            })
            .unwrap();
        db.end_session(id, "idle").unwrap();
        assert!(db.total_seconds_since(now() - chrono::Duration::hours(1)).unwrap() >= 29);
        assert_eq!(db.recent_sessions(10).unwrap().len(), 1);
    }
}
