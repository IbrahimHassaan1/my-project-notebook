//! # ink-geometry
//!
//! The geometry kernel for Inkfinity. Pure `f64` math with no external
//! dependencies so that it can compile for native shells and
//! `wasm32-unknown-unknown` alike.
//!
//! Design rules (see `docs/architecture/overview.md`):
//! - All coordinates are 64-bit floats. Precision-sensitive code must be
//!   written to survive extreme zoom levels and far-from-origin positions.
//! - Paths use the compact verb + point-array representation (Skia/lyon
//!   style) so they serialize densely and tessellate directly.
//! - Spatial indexing is tile based, which stays correct on an infinite
//!   canvas with extreme coordinates (a classic quadtree rooted at the
//!   origin loses precision or depth far from the origin).

mod affine;
mod boolean;
mod color;
mod dash;
mod error;
mod fit;
mod nodes;
mod path;
mod random;
mod rect;
mod simplify;
mod spatial;
mod vec2;

pub use affine::Affine;
pub use boolean::{PathOp, boolean_loops, boolean_paths};
pub use color::Rgba8;
pub use dash::dash_path;
pub use error::GeometryError;
pub use fit::{
    catmull_rom_path, eval_cubic, fit_cubic, fit_cubic_with_params, fit_cubics, fit_path,
    moving_average, polyline_length, walk_polyline,
};
pub use nodes::{
    Handle, NodeKind, PathNode, SegmentHit, Subpath, closest_on_subpath, cubic_segment,
    nodes_to_path, path_to_nodes, remove_node, set_handle, set_node_kind, split_segment,
    translate_node,
};
pub use path::{FlattenedSubpath, Path, PathSegment, Verb};
pub use random::XorShift64;
pub use rect::Rect;
pub use simplify::{SimplifyReport, point_segment_distance, simplify_path, simplify_polyline};
pub use spatial::TileIndex;
pub use vec2::Vec2;
