// @generated-style schema, kept in sync with `migrations/` by hand
// (regenerate with `diesel print-schema` if you have the CLI).

diesel::table! {
    accounts (id) {
        id -> Integer,
        user_id -> Text,
        display_name -> Nullable<Text>,
        email -> Nullable<Text>,
        credentials_json -> Text,
        is_active -> Bool,
        created_at -> Timestamp,
        updated_at -> Timestamp,
    }
}

diesel::table! {
    environments (id) {
        id -> Text,
        account_id -> Integer,
        name -> Text,
        metadata_json -> Text,
        last_seen_at -> Timestamp,
    }
}

diesel::table! {
    sessions (id) {
        id -> Integer,
        environment_id -> Text,
        thread_id -> Text,
        project_name -> Nullable<Text>,
        thread_title -> Nullable<Text>,
        provider -> Nullable<Text>,
        model -> Nullable<Text>,
        last_status -> Text,
        started_at -> Timestamp,
        ended_at -> Nullable<Timestamp>,
    }
}

diesel::joinable!(environments -> accounts (account_id));
diesel::allow_tables_to_appear_in_same_query!(accounts, environments, sessions);
