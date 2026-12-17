//! The Kervan documentation website generator.
//!
//! It turns `website/content/**/*.md` into a static site in `website/dist`, using the
//! templates and assets in `website/theme`. Code samples come from the golden project.
//! Every problem it finds (a broken link, a missing golden region, a bad front matter)
//! stops the build, and all of them are reported at once.

pub mod content;
pub mod error;
pub mod markdown;
pub mod paths;
pub mod render;
pub mod serve;
pub mod site;

pub use error::{BuildError, BuildErrors};
pub use paths::Paths;
pub use render::{BuildReport, build};
