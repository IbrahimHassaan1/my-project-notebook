//! Frame instrumentation (E2-T4.5).
//!
//! Every frame plan carries a [`FrameStats`] snapshot: object counts
//! (total / submitted / culled), draw-call and geometry counts, and the
//! time spent in tessellation versus the whole planning pass. The
//! benchmark harness (E2-T7) reads these fields to report median frame
//! time and to gate regressions in CI.

use std::time::Duration;

/// Counters and timings for one rendered frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Objects in the page scene.
    pub total_objects: usize,
    /// Objects that passed culling and were tessellated.
    pub submitted_objects: usize,
    /// Objects skipped by culling (or with nothing to paint).
    pub culled_objects: usize,
    /// Draw calls in the plan.
    pub batches: usize,
    /// Total vertices across all batches.
    pub vertices: usize,
    /// Total triangles across all batches.
    pub triangles: usize,
    /// Fill meshes produced.
    pub fill_meshes: usize,
    /// Stroke meshes produced.
    pub stroke_meshes: usize,
    /// Time spent tessellating geometry.
    pub tessellation_time: Duration,
    /// Time for the whole planning pass (culling + tessellation + batching).
    pub total_time: Duration,
}

/// Per-frame culling summary (used inside [`FrameStats`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CullStats {
    /// Objects in the scene.
    pub total: usize,
    /// Objects selected as visible.
    pub submitted: usize,
    /// Objects rejected.
    pub culled: usize,
}

/// Receives one [`FrameStats`] per planned frame.
///
/// Shells implement this to feed on-screen frame counters or profiling
/// overlays; the benchmark harness implements it to aggregate samples.
pub trait FrameObserver {
    /// Called once per planned frame.
    fn on_frame(&mut self, stats: &FrameStats);
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Collector {
        frames: Vec<FrameStats>,
    }

    impl FrameObserver for Collector {
        fn on_frame(&mut self, stats: &FrameStats) {
            self.frames.push(*stats);
        }
    }

    #[test]
    fn observer_receives_frame_stats() {
        let mut collector = Collector { frames: Vec::new() };
        let stats = FrameStats {
            total_objects: 3,
            batches: 2,
            ..FrameStats::default()
        };
        collector.on_frame(&stats);
        assert_eq!(collector.frames, vec![stats]);
    }
}
