CREATE TABLE accounts (
    id               INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
    user_id          TEXT    NOT NULL UNIQUE,
    display_name     TEXT,
    email            TEXT,
    -- opaque, auth-crate-owned JSON (tokens, expiry, session id ...)
    credentials_json TEXT    NOT NULL,
    is_active        BOOLEAN NOT NULL DEFAULT 1,
    created_at       TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at       TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE environments (
    id            TEXT PRIMARY KEY NOT NULL,
    account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name          TEXT    NOT NULL,
    metadata_json TEXT    NOT NULL DEFAULT '{}',
    last_seen_at  TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE sessions (
    id             INTEGER PRIMARY KEY AUTOINCREMENT NOT NULL,
    environment_id TEXT    NOT NULL,
    thread_id      TEXT    NOT NULL,
    project_name   TEXT,
    thread_title   TEXT,
    provider       TEXT,
    model          TEXT,
    last_status    TEXT    NOT NULL,
    started_at     TIMESTAMP NOT NULL,
    ended_at       TIMESTAMP
);

CREATE INDEX sessions_thread_idx ON sessions(environment_id, thread_id);
CREATE INDEX sessions_started_idx ON sessions(started_at);
