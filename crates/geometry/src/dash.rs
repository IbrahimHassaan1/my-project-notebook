//! Dash-pattern splitting for stroked paths (E4-T5.1).
//!
//! `ink_geometry` deliberately keeps the path model free of dash state:
//! dashing is a *derived* geometry operation. [`dash_path`] flattens curves
//! at a caller-chosen tolerance and cuts the polylines into on/off runs,
//! emitting one open subpath per dash. The result tessellates through the
//! existing stroke pipeline with no renderer changes.

use crate::path::Path;
use crate::vec2::Vec2;

/// Splits `path` into dashes following `pattern` (alternating on/off
/// lengths in world units, at least two entries, even count).
///
/// `tolerance` is the flattening tolerance for curved segments (world
/// units). The pattern phase restarts at every subpath (matching how the
/// shells map SVG `stroke-dasharray` without `stroke-dashoffset`).
///
/// Degenerate input — an empty or odd-length pattern, non-finite or
/// negative entries, or a pattern that is all zeros — returns a copy of
/// the path unchanged (dashing must never destroy geometry).
#[must_use]
pub fn dash_path(path: &Path, pattern: &[f64], tolerance: f64) -> Path {
    if !pattern_is_valid(pattern) {
        return path.clone();
    }
    let mut out = Path::new();
    for subpath in path.flatten_subpaths(tolerance) {
        if subpath.points.len() < 2 {
            // A subpath without a segment draws nothing when stroked, so
            // it carries no dashes either.
            continue;
        }
        dash_subpath(&subpath.points, pattern, &mut out);
    }
    out
}

fn pattern_is_valid(pattern: &[f64]) -> bool {
    pattern.len() >= 2
        && pattern.len() % 2 == 0
        && pattern.iter().all(|d| d.is_finite() && *d >= 0.0)
        && pattern.iter().sum::<f64>() > 0.0
}

fn dash_subpath(points: &[Vec2], pattern: &[f64], out: &mut Path) {
    // Pattern state: index into `pattern`, remaining length of the current
    // entry. Even indices are "on", odd indices are "off". Leading
    // zero-length entries are skipped up front so a degenerate lead-in
    // cannot stall the walk.
    let mut index = 0usize;
    let mut remaining = pattern[0];
    let mut on = true;
    while remaining <= 0.0 {
        index = (index + 1) % pattern.len();
        remaining = pattern[index];
        on = index % 2 == 0;
    }
    let mut run: Vec<Vec2> = Vec::new();
    if on {
        run.push(points[0]);
    }

    for pair in points.windows(2) {
        let (mut from, to) = (pair[0], pair[1]);
        let mut seg = from.distance(to);
        if seg <= 0.0 || seg.is_nan() {
            continue;
        }
        let dir = (to - from) / seg;
        while seg > 0.0 {
            if remaining >= seg {
                // The whole segment fits into the current entry.
                remaining -= seg;
                if on {
                    run.push(to);
                }
                seg = 0.0;
                if remaining <= 0.0 {
                    advance(
                        pattern,
                        &mut index,
                        &mut remaining,
                        &mut on,
                        &mut run,
                        to,
                        out,
                    );
                }
            } else {
                // Cut the segment at the pattern boundary.
                let cut = from + dir * remaining;
                if on {
                    run.push(cut);
                    finish_run(&mut run, out);
                }
                from = cut;
                seg -= remaining;
                advance(
                    pattern,
                    &mut index,
                    &mut remaining,
                    &mut on,
                    &mut run,
                    from,
                    out,
                );
            }
        }
    }
    finish_run(&mut run, out);
}

/// Moves to the next pattern entry (wrapping across the period). Empty
/// entries are skipped so a zero-length entry cannot stall the walk.
fn advance(
    pattern: &[f64],
    index: &mut usize,
    remaining: &mut f64,
    on: &mut bool,
    run: &mut Vec<Vec2>,
    at: Vec2,
    out: &mut Path,
) {
    for _ in 0..=pattern.len() {
        *index = (*index + 1) % pattern.len();
        *remaining = pattern[*index];
        *on = *index % 2 == 0;
        if *remaining > 0.0 {
            if *on {
                if run.last() != Some(&at) {
                    run.push(at);
                }
            } else {
                finish_run(run, out);
            }
            return;
        }
    }
    // Unreachable for a valid pattern (at least one entry > 0), but never
    // loop forever if called defensively.
}

fn finish_run(run: &mut Vec<Vec2>, out: &mut Path) {
    if run.len() >= 2 {
        out.move_to(run[0]);
        for p in &run[1..] {
            out.line_to(*p);
        }
    }
    run.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_path(len: f64) -> Path {
        let mut path = Path::new();
        path.move_to(Vec2::ZERO);
        path.line_to(Vec2::new(len, 0.0));
        path
    }

    fn subpath_lengths(path: &Path) -> Vec<f64> {
        path.flatten_subpaths(0.01)
            .into_iter()
            .map(|s| super::super::fit::polyline_length(&s.points))
            .collect()
    }

    #[test]
    fn even_line_splits_into_equal_dashes() {
        let path = line_path(100.0);
        let dashed = dash_path(&path, &[10.0, 10.0], 0.1);
        let lengths = subpath_lengths(&dashed);
        assert_eq!(lengths.len(), 5, "5 on-dashes in 100 units");
        for len in lengths {
            assert!((len - 10.0).abs() < 1e-9, "dash length {len}");
        }
    }

    #[test]
    fn partial_last_dash_is_clipped() {
        let path = line_path(25.0);
        let dashed = dash_path(&path, &[10.0, 10.0], 0.1);
        let lengths = subpath_lengths(&dashed);
        assert_eq!(lengths.len(), 2);
        assert!((lengths[1] - 5.0).abs() < 1e-9);
    }

    #[test]
    fn multi_entry_pattern_cycles() {
        // 3 on / 2 off / 1 on / 4 off: period 10. Over 12 units the walk
        // covers runs of 3 and 1, then clips the next cycle's first run
        // at the end of the line.
        let path = line_path(12.0);
        let dashed = dash_path(&path, &[3.0, 2.0, 1.0, 4.0], 0.1);
        let lengths = subpath_lengths(&dashed);
        assert_eq!(lengths.len(), 3, "runs 3 + 1 + 2(clipped)");
        assert!((lengths[0] - 3.0).abs() < 1e-9);
        assert!((lengths[1] - 1.0).abs() < 1e-9);
        assert!((lengths[2] - 2.0).abs() < 1e-9);
    }

    #[test]
    fn closed_ring_wraps_around_the_seam() {
        let mut path = Path::new();
        path.move_to(Vec2::ZERO);
        path.line_to(Vec2::new(20.0, 0.0));
        path.line_to(Vec2::new(20.0, 20.0));
        path.line_to(Vec2::new(0.0, 20.0));
        path.close();
        // Perimeter 80: 20/20 runs give exactly two full on-runs.
        let dashed = dash_path(&path, &[20.0, 20.0], 0.1);
        let lengths = subpath_lengths(&dashed);
        assert_eq!(lengths.len(), 2);
        for len in lengths {
            assert!((len - 20.0).abs() < 1e-9, "dash length {len}");
        }
    }

    #[test]
    fn curves_are_flattened_before_dashing() {
        let mut path = Path::new();
        path.push_ellipse(Vec2::new(0.0, 0.0), 50.0, 50.0);
        let dashed = dash_path(&path, &[10.0, 5.0], 0.05);
        let lengths = subpath_lengths(&dashed);
        assert!(lengths.len() > 5, "many dashes around the ellipse");
        // Every dash is close to 10 units (some clipped at subpath end).
        let full: Vec<f64> = lengths.iter().copied().filter(|l| *l > 9.0).collect();
        assert!(full.len() > 5);
        for len in full {
            assert!((len - 10.0).abs() < 0.02, "dash length {len}");
        }
    }

    #[test]
    fn invalid_patterns_return_the_path_unchanged() {
        let path = line_path(10.0);
        for bad in [
            vec![].as_slice(),
            &[1.0],
            &[1.0, -1.0],
            &[0.0, 0.0],
            &[f64::NAN, 1.0],
        ] {
            let dashed = dash_path(&path, bad, 0.1);
            assert_eq!(dashed, path, "pattern {bad:?} must not modify");
        }
    }

    #[test]
    fn zero_length_entries_do_not_stall() {
        let path = line_path(10.0);
        let dashed = dash_path(&path, &[0.0, 5.0, 5.0, 0.0], 0.1);
        let lengths = subpath_lengths(&dashed);
        assert_eq!(lengths.len(), 1);
        assert!((lengths[0] - 5.0).abs() < 1e-9);
    }
}
