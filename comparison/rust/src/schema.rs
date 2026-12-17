//! The tables, as the migrations create them. Keep in step with migrations/ by hand.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnType {
    BigInt,
    Integer,
    Varchar(usize),
    Text,
    Boolean,
    Timestamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: &'static str,
    pub ty: ColumnType,
    pub nullable: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Table {
    pub name: &'static str,
    pub columns: &'static [Column],
}

impl Table {
    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }
}

const fn col(name: &'static str, ty: ColumnType) -> Column {
    Column { name, ty, nullable: false }
}

const fn nullable(name: &'static str, ty: ColumnType) -> Column {
    Column { name, ty, nullable: true }
}

use ColumnType::*;

pub static USERS: Table = Table {
    name: "users",
    columns: &[
        col("id", BigInt),
        col("email", Varchar(255)),
        col("name", Varchar(50)),
        nullable("age", Integer),
        nullable("created_at", Timestamp),
        nullable("updated_at", Timestamp),
    ],
};

pub static POSTS: Table = Table {
    name: "posts",
    columns: &[
        col("id", BigInt),
        col("user_id", BigInt),
        col("title", Varchar(200)),
        col("body", Text),
        col("published", Boolean),
        nullable("created_at", Timestamp),
        nullable("updated_at", Timestamp),
        nullable("deleted_at", Timestamp),
    ],
};

pub static TAGS: Table = Table { name: "tags", columns: &[col("id", BigInt), col("name", Varchar(50))] };
