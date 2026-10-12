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
mod color;
mod error;
mod path;
mod random;
mod rect;
mod spatial;
mod vec2;

pub use affine::Affine;
pub use color::Rgba8;
pub use error::GeometryError;
pub use path::{Path, PathSegment, Verb};
pub use random::XorShift64;
pub use rect::Rect;
pub use spatial::TileIndex;
pub use vec2::Vec2;
