use chrono::NaiveDateTime;
use diesel::prelude::*;
use serde::Serialize;

use crate::schema::{accounts, environments, sessions};

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = accounts)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct Account {
    pub id: i32,
    pub user_id: String,
    pub display_name: Option<String>,
    pub email: Option<String>,
    #[serde(skip)]
    pub credentials_json: String,
    pub is_active: bool,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = accounts)]
pub struct UpsertAccount<'a> {
    pub user_id: &'a str,
    pub display_name: Option<&'a str>,
    pub email: Option<&'a str>,
    pub credentials_json: &'a str,
    pub is_active: bool,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = environments)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct Environment {
    pub id: String,
    pub account_id: i32,
    pub name: String,
    pub metadata_json: String,
    pub last_seen_at: NaiveDateTime,
}

#[derive(Debug, Insertable, AsChangeset)]
#[diesel(table_name = environments)]
pub struct UpsertEnvironment<'a> {
    pub id: &'a str,
    pub account_id: i32,
    pub name: &'a str,
    pub metadata_json: &'a str,
    pub last_seen_at: NaiveDateTime,
}

#[derive(Debug, Clone, Queryable, Selectable, Identifiable, Serialize)]
#[diesel(table_name = sessions)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct Session {
    pub id: i32,
    pub environment_id: String,
    pub thread_id: String,
    pub project_name: Option<String>,
    pub thread_title: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub last_status: String,
    pub started_at: NaiveDateTime,
    pub ended_at: Option<NaiveDateTime>,
}

#[derive(Debug, Insertable)]
#[diesel(table_name = sessions)]
pub struct NewSession<'a> {
    pub environment_id: &'a str,
    pub thread_id: &'a str,
    pub project_name: Option<&'a str>,
    pub thread_title: Option<&'a str>,
    pub provider: Option<&'a str>,
    pub model: Option<&'a str>,
    pub last_status: &'a str,
    pub started_at: NaiveDateTime,
}
