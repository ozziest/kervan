//! A hand-written schema, as `kervan schema pull` would generate it.
#![allow(dead_code)]

pub mod users {
    use kervan::schema::{Column, ColumnType, Table};

    pub const TABLE: Table = Table::new("users", ID, &[ID, EMAIL, NAME, AGE, CREATED_AT, UPDATED_AT]);

    pub const ID: Column = Column::new("users", "id", ColumnType::BigInt);
    pub const EMAIL: Column = Column::new("users", "email", ColumnType::Varchar(255));
    pub const NAME: Column = Column::new("users", "name", ColumnType::Varchar(50));
    pub const AGE: Column = Column::new("users", "age", ColumnType::Integer).nullable();
    pub const CREATED_AT: Column = Column::new("users", "created_at", ColumnType::Timestamp).nullable();
    pub const UPDATED_AT: Column = Column::new("users", "updated_at", ColumnType::Timestamp).nullable();
}

pub mod posts {
    use kervan::schema::{Column, ColumnType, Table};

    pub const TABLE: Table = Table::new("posts", ID, &[ID, TITLE, USER_ID, DELETED_AT]);

    pub const ID: Column = Column::new("posts", "id", ColumnType::BigInt);
    pub const TITLE: Column = Column::new("posts", "title", ColumnType::Text);
    pub const USER_ID: Column = Column::new("posts", "user_id", ColumnType::BigInt).nullable();
    pub const DELETED_AT: Column = Column::new("posts", "deleted_at", ColumnType::Timestamp).nullable();
}

pub mod comments {
    use kervan::schema::{Column, ColumnType, Table};

    pub const TABLE: Table = Table::new("comments", ID, &[ID, POST_ID, BODY]);

    pub const ID: Column = Column::new("comments", "id", ColumnType::BigInt);
    pub const POST_ID: Column = Column::new("comments", "post_id", ColumnType::BigInt);
    pub const BODY: Column = Column::new("comments", "body", ColumnType::Text);
}

pub mod relations {
    use kervan::schema::Relation;

    use super::{comments, posts, users};

    pub const POST_COMMENTS: Relation = Relation::has_many("comments", posts::ID, comments::POST_ID);
    pub const POST_AUTHOR: Relation = Relation::has_one("author", posts::USER_ID, users::ID);
    pub const USER_POSTS: Relation = Relation::has_many("posts", users::ID, posts::USER_ID);
}

pub mod notes {
    use kervan::schema::{Column, ColumnType, Table};

    pub const TABLE: Table = Table::new("notes", ID, &[ID, TITLE, DELETED_AT]);

    pub const ID: Column = Column::new("notes", "id", ColumnType::BigInt);
    pub const TITLE: Column = Column::new("notes", "title", ColumnType::Text);
    pub const DELETED_AT: Column = Column::new("notes", "deleted_at", ColumnType::Timestamp).nullable();
}

pub fn ddl(backend: &str) -> String {
    match backend {
        "postgres" => "
            CREATE TABLE users (
                id BIGSERIAL PRIMARY KEY,
                email VARCHAR(255) NOT NULL,
                name VARCHAR(50) NOT NULL,
                age INT,
                created_at TIMESTAMPTZ,
                updated_at TIMESTAMPTZ
            );
            CREATE TABLE posts (id BIGSERIAL PRIMARY KEY, title TEXT NOT NULL, user_id BIGINT REFERENCES users (id), deleted_at TIMESTAMPTZ);
            CREATE TABLE comments (id BIGSERIAL PRIMARY KEY, post_id BIGINT NOT NULL REFERENCES posts (id), body TEXT NOT NULL);
            CREATE TABLE notes (id BIGSERIAL PRIMARY KEY, title TEXT NOT NULL, deleted_at TIMESTAMPTZ)"
            .into(),
        "mysql" => "
            CREATE TABLE users (
                id BIGINT AUTO_INCREMENT PRIMARY KEY,
                email VARCHAR(255) NOT NULL,
                name VARCHAR(50) NOT NULL,
                age INT,
                created_at DATETIME(6),
                updated_at DATETIME(6)
            );
            CREATE TABLE posts (id BIGINT AUTO_INCREMENT PRIMARY KEY, title TEXT NOT NULL, user_id BIGINT REFERENCES users (id), deleted_at DATETIME(6));
            CREATE TABLE comments (id BIGINT AUTO_INCREMENT PRIMARY KEY, post_id BIGINT NOT NULL REFERENCES posts (id), body TEXT NOT NULL);
            CREATE TABLE notes (id BIGINT AUTO_INCREMENT PRIMARY KEY, title TEXT NOT NULL, deleted_at DATETIME(6))"
            .into(),
        _ => "
            CREATE TABLE users (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                email VARCHAR(255) NOT NULL,
                name VARCHAR(50) NOT NULL,
                age INT,
                created_at TIMESTAMP,
                updated_at TIMESTAMP
            );
            CREATE TABLE posts (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, user_id INTEGER REFERENCES users (id), deleted_at TIMESTAMP);
            CREATE TABLE comments (id INTEGER PRIMARY KEY AUTOINCREMENT, post_id INTEGER NOT NULL REFERENCES posts (id), body TEXT NOT NULL);
            CREATE TABLE notes (id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL, deleted_at TIMESTAMP)"
            .into(),
    }
}
