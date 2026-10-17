//! Colophon core: the book model, project storage and validation shared by the
//! editor, the exporters, the importers and the command line.

pub mod assets;
pub mod demo;
pub mod edit;
pub mod factory;
pub mod geom;
pub mod model;
pub mod project;
pub mod validate;
pub mod xhtml;

pub use geom::{Color, Rect, Size};
pub use edit::{BookProps, EditError, Op, Touched};
pub use model::*;
pub use project::{Project, new_uuid};
pub use validate::{Issue, Severity, validate};
