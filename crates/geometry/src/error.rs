use std::fmt;

/// Errors produced by the geometry kernel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeometryError {
    /// A coordinate or transform component was NaN or infinite.
    NonFiniteCoordinate,
    /// A transform could not be inverted (determinant ~ 0).
    NonInvertibleTransform,
    /// A path's verb / point counts are inconsistent.
    MalformedPath {
        /// Human-readable detail for diagnostics.
        detail: String,
    },
}

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteCoordinate => write!(f, "coordinate is not finite"),
            Self::NonInvertibleTransform => write!(f, "transform is not invertible"),
            Self::MalformedPath { detail } => write!(f, "malformed path: {detail}"),
        }
    }
}

impl std::error::Error for GeometryError {}
