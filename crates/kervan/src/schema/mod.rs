//! Generated schema types. `kervan schema pull` writes `src/schema/*.rs` files that contain only
//! `const` values of these types. Nothing here reads the database at runtime.

mod column;
mod column_type;
mod fixed;
mod relation;
mod table;

pub use column::Column;
pub use column_type::{ColumnType, EnumType};
pub use fixed::{Fixed, FixedEq, FixedValue, MAX_FIXED};
pub use relation::{Pivot, Relation, RelationKind};
pub use table::Table;
