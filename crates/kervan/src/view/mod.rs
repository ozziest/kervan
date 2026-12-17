//! Output shapes. A `View` decides what a row looks like in a response:
//! which columns are hidden and which functions reshape it. Hooks always see the raw row; the
//! view runs last, on the response only.
//!
//! Fixed order: `view.map(..)` (in order) → `Api::map_records(..)` (in order) → `view.hide(..)`.
//! Hidden columns are removed last, so no map function can bring one back by accident.

mod map;
mod presenter;
mod spec;

pub use map::RecordMap;
pub(crate) use presenter::Presenter;
pub use spec::View;
