use serde_json::Value;

/// How Kervan makes the primary key of a new row, for tables whose key the database does not
/// generate (`id uuid PRIMARY KEY` without a default). Written explicitly on the endpoint
/// (`insert().key(Key::uuid_v7())`) or on a nested relation (`Nested::..().key(Key::uuid_v7())`);
/// nothing is generated without it. The client can never send the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    kind: KeyKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KeyKind {
    UuidV7,
}

impl Key {
    /// A new UUIDv7 (time ordered), as text: `0193e5a2-7c4b-7d1e-9a3f-2b6c8d0e4f51`. For `uuid`
    /// and `text` key columns.
    pub const fn uuid_v7() -> Self {
        Self { kind: KeyKind::UuidV7 }
    }

    pub(crate) fn generate(self) -> Value {
        match self.kind {
            KeyKind::UuidV7 => Value::String(uuid::Uuid::now_v7().to_string()),
        }
    }

    /// For `--explain`.
    pub(crate) fn describe(self) -> &'static str {
        match self.kind {
            KeyKind::UuidV7 => "uuid v7",
        }
    }

    /// The key column types this generator fills.
    pub(crate) fn fits(self, ty: crate::schema::ColumnType) -> bool {
        use crate::schema::ColumnType;
        match self.kind {
            KeyKind::UuidV7 => matches!(ty, ColumnType::Uuid | ColumnType::Text | ColumnType::Varchar(_)),
        }
    }
}
