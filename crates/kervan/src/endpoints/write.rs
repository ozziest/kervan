use super::Endpoint;
use crate::form::Form;
use crate::rules::Rules;
use crate::schema::{Column, Relation};

/// The parts of a write endpoint `WriteEndpoint` changes. Its fields are private to Kervan, so
/// only `Insert`, `Update` and `Patch` can implement the trait.
#[doc(hidden)]
pub struct WriteParts<'a> {
    pub(crate) form: &'a mut Form,
    pub(crate) references: &'a mut Vec<Relation>,
}

/// Methods the three write endpoints (`insert`, `update`, `patch`) share. This is what lets one
/// function configure all three:
///
/// ```no_run
/// use kervan::prelude::*;
/// # use kervan::schema::{Column, ColumnType, Table};
/// # const ID: Column = Column::new("users", "id", ColumnType::BigInt);
/// # const TABLE: Table = Table::new("users", ID, &[ID]);
/// fn write(endpoint: &mut impl WriteEndpoint) {
///     endpoint.transaction().reject_unknown();
/// }
/// let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
/// let users = api.resource("users", &TABLE);
/// users.insert().with(write);
/// users.update().with(write);
/// users.patch().with(write);
/// ```
///
/// A read endpoint is not a write endpoint:
///
/// ```compile_fail,E0277
/// use kervan::prelude::*;
/// # use kervan::schema::{Column, ColumnType, Table};
/// # const ID: Column = Column::new("users", "id", ColumnType::BigInt);
/// # const TABLE: Table = Table::new("users", ID, &[ID]);
/// fn write(endpoint: &mut impl WriteEndpoint) { endpoint.reject_unknown(); }
/// let mut api = Api::new(AppConfig::default(), Database::lazy_for_tests(), ());
/// api.resource("users", &TABLE).paginate(PerPage { default: 10, min: 1, max: 10 }).with(write);
/// ```
pub trait WriteEndpoint: Endpoint {
    #[doc(hidden)]
    fn write_parts(&mut self) -> WriteParts<'_>;

    /// Body keys the client may set (appends).
    fn fillable(&mut self, columns: impl IntoIterator<Item = Column>) -> &mut Self {
        let form = self.write_parts().form;
        *form = std::mem::take(form).fillable(columns);
        self
    }

    /// Validation rules (replaces). `insert` and `update` run them on the sent fields, `patch` on
    /// the stored row with the sent fields on top.
    fn validation(&mut self, rules: Rules) -> &mut Self {
        let form = self.write_parts().form;
        *form = std::mem::take(form).validation(rules);
        self
    }

    /// Unknown body keys are a 400 instead of being dropped (see `Form::reject_unknown`). Once
    /// set, it stays set: a later `.form(..)` does not turn it off.
    fn reject_unknown(&mut self) -> &mut Self {
        let form = self.write_parts().form;
        *form = std::mem::take(form).reject_unknown();
        self
    }

    /// Fillable + rules from a reusable `Form` (replaces both). `reject_unknown` stays on if
    /// either this endpoint or `form` has it, so the order of `.reject_unknown()` and `.form(..)`
    /// does not matter.
    fn form(&mut self, form: Form) -> &mut Self {
        let current = self.write_parts().form;
        let reject_unknown = current.reject_unknown || form.reject_unknown;
        *current = form;
        current.reject_unknown = reject_unknown;
        self
    }

    /// Checks that the `has_one` foreign key of `relation`, when set in the form, points at an
    /// existing row, after validation:
    /// `400 validation` with a `reference` message on `user_id`. Appends; one line per
    /// relation.
    fn must_exist(&mut self, relation: Relation) -> &mut Self {
        self.write_parts().references.push(relation);
        self
    }
}
