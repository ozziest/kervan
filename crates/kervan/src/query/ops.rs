/// A filter operator a client can use in `q`, once the endpoint allows it on a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    /// `{"age": 18}` → `age = 18`
    Eq,
    /// `{"age.$not": 18}` → `age <> 18`
    NotEq,
    /// `.$gt`, `.$gte`, `.$lt`, `.$lte`
    Gt,
    Gte,
    Lt,
    Lte,
    /// `{"name.$like": "*Ada*"}` → `name LIKE '%Ada%'` (string columns only)
    Like,
    NotLike,
    /// Case-insensitive LIKE. PostgreSQL only (`KERVAN-E014`).
    ILike,
    NotILike,
    /// `{"id.$in": [1, 2]}`
    In,
    NotIn,
    /// `{"age.$between": [18, 30]}`
    Between,
    NotBetween,
    /// `{"age": null}` → `age IS NULL`
    Null,
    /// `{"age.$not": null}` → `age IS NOT NULL`
    NotNull,
}

/// Ready-made operator groups. Plain consts; read them to see what they allow.
pub struct Ops;

impl Ops {
    pub const EQUALITY: &'static [Op] = &[Op::Eq, Op::NotEq];
    pub const COMPARE: &'static [Op] = &[Op::Eq, Op::NotEq, Op::Gt, Op::Gte, Op::Lt, Op::Lte];
    pub const RANGE: &'static [Op] = &[Op::Between, Op::NotBetween];
    pub const SET: &'static [Op] = &[Op::In, Op::NotIn];
    pub const NULLS: &'static [Op] = &[Op::Null, Op::NotNull];
    pub const TEXT: &'static [Op] = &[Op::Eq, Op::NotEq, Op::Like, Op::NotLike];
    /// PostgreSQL only.
    pub const TEXT_CI: &'static [Op] = &[Op::ILike, Op::NotILike];
}

impl Op {
    /// The `q` suffix: `""` for Eq, `"$gt"`, `"$notLike"`, ...
    pub fn suffix(&self) -> &'static str {
        match self {
            Op::Eq | Op::Null => "",
            Op::NotEq | Op::NotNull => "$not",
            Op::Gt => "$gt",
            Op::Gte => "$gte",
            Op::Lt => "$lt",
            Op::Lte => "$lte",
            Op::Like => "$like",
            Op::NotLike => "$notLike",
            Op::ILike => "$iLike",
            Op::NotILike => "$notILike",
            Op::In => "$in",
            Op::NotIn => "$notIn",
            Op::Between => "$between",
            Op::NotBetween => "$notBetween",
        }
    }

    /// The SQL-ish label for messages and `--explain`: `=`, `<>`, `like`, `in`, `is null` ...
    pub fn label(&self) -> &'static str {
        match self {
            Op::Eq => "=",
            Op::NotEq => "<>",
            Op::Gt => ">",
            Op::Gte => ">=",
            Op::Lt => "<",
            Op::Lte => "<=",
            Op::Like => "like",
            Op::NotLike => "not like",
            Op::ILike => "ilike",
            Op::NotILike => "not ilike",
            Op::In => "in",
            Op::NotIn => "not in",
            Op::Between => "between",
            Op::NotBetween => "not between",
            Op::Null => "is null",
            Op::NotNull => "is not null",
        }
    }

    /// The LIKE family needs a string column (`KERVAN-E012`).
    pub fn is_like(&self) -> bool {
        matches!(self, Op::Like | Op::NotLike | Op::ILike | Op::NotILike)
    }

    pub fn is_case_insensitive(&self) -> bool {
        matches!(self, Op::ILike | Op::NotILike)
    }

    /// Ordering comparisons (`KERVAN-E015` on SQLite NUMERIC, which compares text).
    pub fn is_ordering(&self) -> bool {
        matches!(self, Op::Gt | Op::Gte | Op::Lt | Op::Lte | Op::Between | Op::NotBetween)
    }

    /// The operator a `q` suffix names. `None` for an unknown suffix.
    pub(crate) fn from_suffix(suffix: &str) -> Option<Op> {
        [
            Op::Eq,
            Op::NotEq,
            Op::Gt,
            Op::Gte,
            Op::Lt,
            Op::Lte,
            Op::Like,
            Op::NotLike,
            Op::ILike,
            Op::NotILike,
            Op::In,
            Op::NotIn,
            Op::Between,
            Op::NotBetween,
        ]
        .into_iter()
        .find(|op| op.suffix() == suffix)
    }
}
