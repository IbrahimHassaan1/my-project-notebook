//! # ink-tools
//!
//! The interactive tool layer: turns raw input events into editable model
//! objects. Everything here is UI-framework agnostic — tools operate on
//! [`ink_core`] and [`ink_geometry`] types and expose plain state machines,
//! so the same logic drives the native shell and the wasm bindings.
//!
//! Module map:
//! - [`input`]: the stroke input pipeline (screen → canvas capture,
//!   smoothing, simplification) with a cheap in-progress preview path
//! - [`pen`]: the Bezier pen tool (anchors + handle dragging)
//! - [`shape`]: shape primitives (rectangle, ellipse, polygon, line)
//! - [`snap`]: snapping, constraint modifiers and numeric input
//! - [`node_edit`]: direct node/handle editing of an existing path
//! - [`boolean`]: union/subtract/intersect/exclude between objects (E4-T4)
//! - [`optimize`]: large-artwork layer optimization (E3-T7.3)

pub mod boolean;
pub mod input;
pub mod node_edit;
pub mod optimize;
pub mod pen;
pub mod shape;
pub mod snap;

pub use boolean::{boolean_objects, boolean_objects_as_new};
pub use input::{Stroke, StrokeBuilder, StrokeConfig, StrokeSample, width_for_pressure};
pub use node_edit::NodeEditSession;
pub use optimize::{OptimizeReport, merge_same_style, simplify_scene};
pub use pen::PenTool;
pub use shape::{ShapeKind, ShapeModifiers, ellipse_path, line_path, polygon_path, rect_path};
pub use snap::{SnapConfig, SnapEngine, parse_numeric_point};
