//! # ink-core
//!
//! The Inkfinity document model: notebooks, pages, vector objects and
//! styles, plus the page camera ([`Viewport`]).
//!
//! The model is deliberately plain data with validation and small, exact
//! operations — all heavy algorithms (tessellation, boolean ops, rendering)
//! live in dedicated crates. Persistence is handled by `ink-storage`, which
//! serializes these types with the versioned binary format.
//!
//! Timestamps are milliseconds since the Unix epoch (`i64`). Identifiers are
//! UUID v4 newtypes. Coordinates are `f64` and flow through [`ink_geometry`].

mod animate;
mod error;
mod gesture;
mod guidance;
mod ids;
mod notebook;
mod scene;
mod style;
#[cfg(feature = "testkit")]
pub mod testkit;
mod text;
mod time;
mod vector;
mod viewport;

pub use animate::{DEFAULT_DURATION_MS, ViewportAnimation, ease_out_cubic, fit_bounds};
pub use error::CoreError;
pub use gesture::{GestureEvent, PointerKind, PointerSample, ViewportController, ViewportResponse};
pub use guidance::{
    ArtworkAction, ArtworkGuidance, EXTREME_BYTES, EXTREME_OBJECTS, GuidanceLevel, LARGE_BYTES,
    LARGE_OBJECTS, assess,
};
pub use ids::{NotebookId, ObjectId, PageId};
pub use notebook::{Notebook, Page};
pub use scene::Scene;
pub use style::{
    BlendMode, Fill, FillRule, Gradient, GradientStop, LineCap, LineJoin, MeshGradient, MeshVertex,
    Paint, Stroke, Style,
};
pub use text::{TextAlign, TextSpec};
pub use time::{TimestampMs, now_ms, set_host_clock};
pub use vector::{ObjectKind, VectorObject, transform_rect};
pub use viewport::{MAX_ZOOM, MIN_ZOOM, Viewport, clamp_zoom};
