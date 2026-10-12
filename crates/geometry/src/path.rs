use crate::affine::Affine;
use crate::error::GeometryError;
use crate::rect::Rect;
use crate::vec2::Vec2;

/// Path verb, mirroring the Skia/lyon representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    /// Starts a new subpath at one point.
    MoveTo,
    /// Straight segment to one point.
    LineTo,
    /// Quadratic Bezier: control point + end point.
    QuadTo,
    /// Cubic Bezier: two control points + end point.
    CubicTo,
    /// Closes the current subpath.
    Close,
}

impl Verb {
    /// Number of points this verb consumes.
    #[must_use]
    pub const fn point_count(self) -> usize {
        match self {
            Self::MoveTo | Self::LineTo => 1,
            Self::QuadTo => 2,
            Self::CubicTo => 3,
            Self::Close => 0,
        }
    }
}

/// A flattened subpath: an ordered polyline plus whether the original
/// subpath was closed.
///
/// Closed subpaths repeat their start point as the final point, so walking
/// consecutive pairs of `points` covers the full ring including the closing
/// segment (same convention as [`Path::flatten`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FlattenedSubpath {
    /// The polyline points.
    pub points: Vec<Vec2>,
    /// Whether the source subpath ended with a `Close` verb.
    pub closed: bool,
}

/// A path segment as yielded by [`Path::segments`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathSegment {
    /// Starts a subpath.
    MoveTo {
        /// Subpath start.
        to: Vec2,
    },
    /// Line segment.
    Line {
        /// Segment start.
        from: Vec2,
        /// Segment end.
        to: Vec2,
    },
    /// Quadratic Bezier segment.
    Quad {
        /// Segment start.
        from: Vec2,
        /// Control point.
        ctrl: Vec2,
        /// Segment end.
        to: Vec2,
    },
    /// Cubic Bezier segment.
    Cubic {
        /// Segment start.
        from: Vec2,
        /// First control point.
        ctrl1: Vec2,
        /// Second control point.
        ctrl2: Vec2,
        /// Segment end.
        to: Vec2,
    },
    /// Closing line back to the subpath start.
    Close {
        /// Segment start.
        from: Vec2,
        /// Subpath start the close returns to.
        to: Vec2,
    },
}

/// A vector path stored as parallel verb and point arrays.
///
/// This is the in-memory and on-disk representation of all drawing geometry.
/// It is intentionally minimal: building, validating, transforming and
/// bounding live here; tessellation lives in `ink-rendering`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    verbs: Vec<Verb>,
    points: Vec<Vec2>,
}

impl Path {
    /// Creates an empty path.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Removes all content.
    pub fn clear(&mut self) {
        self.verbs.clear();
        self.points.clear();
    }

    /// Whether the path has no verbs.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.verbs.is_empty()
    }

    /// The verbs in order.
    #[must_use]
    pub fn verbs(&self) -> &[Verb] {
        &self.verbs
    }

    /// All points, concatenated in verb order.
    #[must_use]
    pub fn points(&self) -> &[Vec2] {
        &self.points
    }

    /// Number of verbs.
    #[must_use]
    pub fn verb_count(&self) -> usize {
        self.verbs.len()
    }

    /// Number of points.
    #[must_use]
    pub fn point_count(&self) -> usize {
        self.points.len()
    }

    /// Appends a `MoveTo`.
    pub fn move_to(&mut self, p: Vec2) {
        self.verbs.push(Verb::MoveTo);
        self.points.push(p);
    }

    /// Appends a `LineTo`.
    pub fn line_to(&mut self, p: Vec2) {
        self.verbs.push(Verb::LineTo);
        self.points.push(p);
    }

    /// Appends a quadratic Bezier.
    pub fn quad_to(&mut self, ctrl: Vec2, to: Vec2) {
        self.verbs.push(Verb::QuadTo);
        self.points.push(ctrl);
        self.points.push(to);
    }

    /// Appends a cubic Bezier.
    pub fn cubic_to(&mut self, ctrl1: Vec2, ctrl2: Vec2, to: Vec2) {
        self.verbs.push(Verb::CubicTo);
        self.points.push(ctrl1);
        self.points.push(ctrl2);
        self.points.push(to);
    }

    /// Appends a `Close` verb (no-op when the path is empty).
    pub fn close(&mut self) {
        if !self.verbs.is_empty() {
            self.verbs.push(Verb::Close);
        }
    }

    /// Rect convenience: appends an axis-aligned rectangle subpath.
    pub fn push_rect(&mut self, rect: &Rect) {
        self.move_to(Vec2::new(rect.x, rect.y));
        self.line_to(Vec2::new(rect.right(), rect.y));
        self.line_to(Vec2::new(rect.right(), rect.bottom()));
        self.line_to(Vec2::new(rect.x, rect.bottom()));
        self.close();
    }

    /// Ellipse convenience: appends an ellipse approximated by 4 cubic Beziers.
    pub fn push_ellipse(&mut self, center: Vec2, rx: f64, ry: f64) {
        const KAPPA: f64 = 0.552_284_749_830_793_4;
        let (cx, cy) = (center.x, center.y);
        self.move_to(Vec2::new(cx + rx, cy));
        self.cubic_to(
            Vec2::new(cx + rx, cy + KAPPA * ry),
            Vec2::new(cx + KAPPA * rx, cy + ry),
            Vec2::new(cx, cy + ry),
        );
        self.cubic_to(
            Vec2::new(cx - KAPPA * rx, cy + ry),
            Vec2::new(cx - rx, cy + KAPPA * ry),
            Vec2::new(cx - rx, cy),
        );
        self.cubic_to(
            Vec2::new(cx - rx, cy - KAPPA * ry),
            Vec2::new(cx - KAPPA * rx, cy - ry),
            Vec2::new(cx, cy - ry),
        );
        self.cubic_to(
            Vec2::new(cx + KAPPA * rx, cy - ry),
            Vec2::new(cx + rx, cy - KAPPA * ry),
            Vec2::new(cx + rx, cy),
        );
        self.close();
    }

    /// Replaces the path contents from raw verb/point arrays after
    /// validating their structural relationship. Used by deserialization.
    ///
    /// # Errors
    /// Returns a [`GeometryError`] when the arrays are inconsistent or any
    /// point is non-finite; the path is left untouched on error.
    pub fn extend_from_parts(
        &mut self,
        verbs: Vec<Verb>,
        points: Vec<Vec2>,
    ) -> Result<(), GeometryError> {
        let candidate = Self { verbs, points };
        candidate.validate()?;
        *self = candidate;
        Ok(())
    }

    /// Validates structural consistency and finiteness.
    ///
    /// # Errors
    /// Returns a [`GeometryError`] describing the first problem found.
    pub fn validate(&self) -> Result<(), GeometryError> {
        let mut needed = 0usize;
        for verb in &self.verbs {
            needed += verb.point_count();
        }
        if needed != self.points.len() {
            return Err(GeometryError::MalformedPath {
                detail: format!(
                    "verbs require {needed} points but {} are present",
                    self.points.len()
                ),
            });
        }
        for (i, p) in self.points.iter().enumerate() {
            if !p.is_finite() {
                return Err(GeometryError::NonFiniteCoordinate);
            }
            let _ = i;
        }
        Ok(())
    }

    /// Iterates over the path segments with resolved starts/ends.
    pub fn segments(&self) -> Segments<'_> {
        Segments {
            path: self,
            verb_index: 0,
            point_index: 0,
            current: None,
            subpath_start: None,
        }
    }

    /// Conservative bounds from all stored points (control points included).
    ///
    /// The result is a superset of the exact curve bounds, which is the
    /// correct trade-off for culling and indexing.
    #[must_use]
    pub fn bounds(&self) -> Option<Rect> {
        Rect::from_points(&self.points)
    }

    /// Returns a new path with `matrix` applied to every point.
    #[must_use]
    pub fn transformed(&self, matrix: &Affine) -> Self {
        Self {
            verbs: self.verbs.clone(),
            points: self
                .points
                .iter()
                .map(|p| matrix.transform_point(*p))
                .collect(),
        }
    }

    /// Approximates the path with polylines, flattening Beziers so that the
    /// chord error stays below `tolerance` (world units).
    ///
    /// Closed subpaths repeat their start point at the end of their polyline.
    #[must_use]
    pub fn flatten(&self, tolerance: f64) -> Vec<Vec<Vec2>> {
        self.flatten_subpaths(tolerance)
            .into_iter()
            .filter(|s| s.points.len() >= 2)
            .map(|s| s.points)
            .collect()
    }

    /// [`Path::flatten`] with per-subpath structure: each polyline carries
    /// whether its subpath was closed. Bare `MoveTo` subpaths (no following
    /// segments) are kept as single-point polylines so callers can preserve
    /// or skip them explicitly.
    #[must_use]
    pub fn flatten_subpaths(&self, tolerance: f64) -> Vec<FlattenedSubpath> {
        let tolerance = if tolerance.is_finite() && tolerance > 0.0 {
            tolerance
        } else {
            0.25
        };
        let mut subpaths: Vec<FlattenedSubpath> = Vec::new();
        let mut current: Option<Vec<Vec2>> = None;
        for segment in self.segments() {
            match segment {
                PathSegment::MoveTo { to } => {
                    if let Some(line) = current.take() {
                        subpaths.push(FlattenedSubpath {
                            points: line,
                            closed: false,
                        });
                    }
                    current = Some(vec![to]);
                }
                PathSegment::Line { from, to } => {
                    start_at(&mut current, from).push(to);
                }
                PathSegment::Quad { from, ctrl, to } => {
                    let line = start_at(&mut current, from);
                    flatten_quad(from, ctrl, to, tolerance, line);
                }
                PathSegment::Cubic {
                    from,
                    ctrl1,
                    ctrl2,
                    to,
                } => {
                    let line = start_at(&mut current, from);
                    flatten_cubic(from, ctrl1, ctrl2, to, tolerance, line);
                }
                PathSegment::Close { to, .. } => {
                    if let Some(mut line) = current.take() {
                        line.push(to);
                        subpaths.push(FlattenedSubpath {
                            points: line,
                            closed: true,
                        });
                    }
                }
            }
        }
        if let Some(line) = current.take() {
            subpaths.push(FlattenedSubpath {
                points: line,
                closed: false,
            });
        }
        subpaths
    }
}

/// Returns the open polyline under construction, starting one at `from`
/// when the previous segment ended a subpath (`MoveTo` or `Close`).
fn start_at(current: &mut Option<Vec<Vec2>>, from: Vec2) -> &mut Vec<Vec2> {
    current.get_or_insert_with(|| vec![from])
}

fn flatten_quad(from: Vec2, ctrl: Vec2, to: Vec2, tolerance: f64, out: &mut Vec<Vec2>) {
    // De Casteljau subdivision with a flatness heuristic.
    let d = ((ctrl - from) + (ctrl - to)).length();
    if d <= tolerance {
        out.push(to);
        return;
    }
    let mid = |a: Vec2, b: Vec2| a.lerp(b, 0.5);
    let a = mid(from, ctrl);
    let b = mid(ctrl, to);
    let m = mid(a, b);
    flatten_quad(from, a, m, tolerance, out);
    flatten_quad(m, b, to, tolerance, out);
}

fn flatten_cubic(
    from: Vec2,
    ctrl1: Vec2,
    ctrl2: Vec2,
    to: Vec2,
    tolerance: f64,
    out: &mut Vec<Vec2>,
) {
    // The deviation of a cubic from its chord is at most 3/4 of the
    // distance from the control points to their linear handle positions.
    let e1 = from + (to - from) * (1.0 / 3.0);
    let e2 = from + (to - from) * (2.0 / 3.0);
    let d = 0.75 * ctrl1.distance(e1).max(ctrl2.distance(e2));
    if d <= tolerance {
        out.push(to);
        return;
    }
    let mid = |a: Vec2, b: Vec2| a.lerp(b, 0.5);
    let a1 = mid(from, ctrl1);
    let a2 = mid(ctrl1, ctrl2);
    let a3 = mid(ctrl2, to);
    let b1 = mid(a1, a2);
    let b2 = mid(a2, a3);
    let m = mid(b1, b2);
    flatten_cubic(from, a1, b1, m, tolerance, out);
    flatten_cubic(m, b2, a3, to, tolerance, out);
}

/// Iterator over resolved path segments.
pub struct Segments<'a> {
    path: &'a Path,
    verb_index: usize,
    point_index: usize,
    current: Option<Vec2>,
    subpath_start: Option<Vec2>,
}

impl Iterator for Segments<'_> {
    type Item = PathSegment;

    fn next(&mut self) -> Option<Self::Item> {
        let verb = *self.path.verbs.get(self.verb_index)?;
        self.verb_index += 1;
        let item = match verb {
            Verb::MoveTo => {
                let to = self.path.points[self.point_index];
                self.point_index += 1;
                self.current = Some(to);
                self.subpath_start = Some(to);
                PathSegment::MoveTo { to }
            }
            Verb::LineTo => {
                let to = self.path.points[self.point_index];
                self.point_index += 1;
                let from = self.current.unwrap_or(to);
                self.current = Some(to);
                PathSegment::Line { from, to }
            }
            Verb::QuadTo => {
                let ctrl = self.path.points[self.point_index];
                let to = self.path.points[self.point_index + 1];
                self.point_index += 2;
                let from = self.current.unwrap_or(ctrl);
                self.current = Some(to);
                PathSegment::Quad { from, ctrl, to }
            }
            Verb::CubicTo => {
                let ctrl1 = self.path.points[self.point_index];
                let ctrl2 = self.path.points[self.point_index + 1];
                let to = self.path.points[self.point_index + 2];
                self.point_index += 3;
                let from = self.current.unwrap_or(ctrl1);
                self.current = Some(to);
                PathSegment::Cubic {
                    from,
                    ctrl1,
                    ctrl2,
                    to,
                }
            }
            Verb::Close => {
                let to = self
                    .subpath_start
                    .unwrap_or_else(|| self.current.unwrap_or(Vec2::ZERO));
                let from = self.current.unwrap_or(to);
                self.current = Some(to);
                self.subpath_start = Some(to);
                PathSegment::Close { from, to }
            }
        };
        Some(item)
    }
}

#[cfg(test)]
mod tests {
    use super::Path;
    use crate::affine::Affine;
    use crate::vec2::Vec2;

    #[test]
    fn validate_ok_and_bad() {
        let mut p = Path::new();
        p.move_to(Vec2::ZERO);
        p.line_to(Vec2::new(10.0, 0.0));
        p.close();
        assert!(p.validate().is_ok());

        let mut bad = Path::new();
        bad.verbs.push(super::Verb::CubicTo);
        assert!(bad.validate().is_err());
    }

    #[test]
    fn bounds_cover_control_points() {
        let mut p = Path::new();
        p.move_to(Vec2::new(0.0, 0.0));
        p.quad_to(Vec2::new(5.0, 10.0), Vec2::new(10.0, 0.0));
        let b = p.bounds().unwrap();
        assert_eq!((b.x, b.y, b.w, b.h), (0.0, 0.0, 10.0, 10.0));
    }

    #[test]
    fn transform_preserves_structure() {
        let mut p = Path::new();
        p.move_to(Vec2::new(0.0, 0.0));
        p.line_to(Vec2::new(1.0, 1.0));
        let t = Affine::translation(10.0, 20.0).compose(&Affine::scale(2.0, 2.0));
        let q = p.transformed(&t);
        assert_eq!(q.verb_count(), p.verb_count());
        assert_eq!(q.points()[1], Vec2::new(22.0, 42.0));
    }

    #[test]
    fn flatten_rectangle_closes() {
        let mut p = Path::new();
        p.push_rect(&crate::rect::Rect::new(0.0, 0.0, 10.0, 5.0));
        let polys = p.flatten(0.1);
        assert_eq!(polys.len(), 1);
        let line = &polys[0];
        assert_eq!(line.first(), line.last());
    }

    #[test]
    fn flatten_ellipse_stays_within_bounds() {
        let mut p = Path::new();
        p.push_ellipse(Vec2::new(0.0, 0.0), 10.0, 10.0);
        let polys = p.flatten(0.05);
        for point in &polys[0] {
            // Every flattened point must stay inside the control polygon.
            assert!(point.x.abs() <= 10.0 + 1e-9);
            assert!(point.y.abs() <= 10.0 + 1e-9);
        }
        assert!(polys[0].len() > 16, "ellipse should flatten to many points");
    }
}
