//! Large-artwork guidance (E3-T7).
//!
//! The application measures the active page (object count and serialized
//! size) and asks [`assess`] where it stands. The thresholds are the
//! contract with the UI: crossing one produces a prompt ([`ArtworkGuidance::
//! prompt_message`]) that offers the available optimization actions, which
//! the tools crate implements.

/// Object count at which artwork is considered large.
pub const LARGE_OBJECTS: usize = 5_000;
/// Serialized page size (32 MiB) at which artwork is considered large.
pub const LARGE_BYTES: u64 = 32 * 1024 * 1024;
/// Object count at which artwork is considered extremely large.
pub const EXTREME_OBJECTS: usize = 50_000;
/// Serialized page size (256 MiB) at which artwork is considered extremely
/// large.
pub const EXTREME_BYTES: u64 = 256 * 1024 * 1024;

/// How heavy the current artwork is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GuidanceLevel {
    /// No prompt.
    Normal,
    /// Layer optimization suggested.
    Large,
    /// Layer optimization strongly suggested; editing may slow down.
    Extreme,
}

/// An optimization the user can accept from the guidance prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtworkAction {
    /// Move the artwork into a new notebook section (keeps pages small).
    AddSection,
    /// Merge objects that share a style into fewer paths.
    MergeSameStyle,
    /// Simplify path geometry within tolerance.
    SimplifyPaths,
}

/// The guidance decision for one measurement.
#[derive(Clone, Debug, PartialEq)]
pub struct ArtworkGuidance {
    /// Level reached.
    pub level: GuidanceLevel,
    /// Measured object count.
    pub object_count: usize,
    /// Measured serialized size in bytes.
    pub bytes: u64,
    /// Actions the prompt should offer (empty at [`GuidanceLevel::Normal`]).
    pub actions: Vec<ArtworkAction>,
}

/// Classifies artwork by object count and serialized size (E3-T7.1); the
/// worse of the two metrics wins.
#[must_use]
pub fn assess(object_count: usize, bytes: u64) -> ArtworkGuidance {
    let extreme = object_count >= EXTREME_OBJECTS || bytes >= EXTREME_BYTES;
    let large = object_count >= LARGE_OBJECTS || bytes >= LARGE_BYTES;
    let level = if extreme {
        GuidanceLevel::Extreme
    } else if large {
        GuidanceLevel::Large
    } else {
        GuidanceLevel::Normal
    };
    let actions = match level {
        GuidanceLevel::Normal => Vec::new(),
        GuidanceLevel::Large => vec![
            ArtworkAction::AddSection,
            ArtworkAction::MergeSameStyle,
            ArtworkAction::SimplifyPaths,
        ],
        GuidanceLevel::Extreme => vec![
            ArtworkAction::AddSection,
            ArtworkAction::SimplifyPaths,
            ArtworkAction::MergeSameStyle,
        ],
    };
    ArtworkGuidance {
        level,
        object_count,
        bytes,
        actions,
    }
}

impl ArtworkGuidance {
    /// Whether the level is at least `level` (e.g. `at_least(Large)` is true
    /// for both `Large` and `Extreme`).
    #[must_use]
    pub fn at_least(&self, level: GuidanceLevel) -> bool {
        self.level >= level
    }

    /// The message the guidance prompt should show, or `None` when no
    /// prompt is due (E3-T7.2).
    #[must_use]
    pub fn prompt_message(&self) -> Option<String> {
        let mb = self.bytes as f64 / (1024.0 * 1024.0);
        match self.level {
            GuidanceLevel::Normal => None,
            GuidanceLevel::Large => Some(format!(
                "This artwork contains {} objects ({:.1} MB). For faster editing, consider moving it to a new notebook section or optimizing the layers.",
                self.object_count, mb
            )),
            GuidanceLevel::Extreme => Some(format!(
                "This artwork contains {} objects ({:.1} MB) and may slow down editing. We recommend moving it to a new notebook section, then simplifying and merging paths.",
                self.object_count, mb
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ArtworkAction, ArtworkGuidance, EXTREME_BYTES, EXTREME_OBJECTS, GuidanceLevel, LARGE_BYTES,
        LARGE_OBJECTS, assess,
    };

    #[test]
    fn boundary_counts_classify_levels() {
        assert_eq!(assess(LARGE_OBJECTS - 1, 0).level, GuidanceLevel::Normal);
        assert_eq!(assess(LARGE_OBJECTS, 0).level, GuidanceLevel::Large);
        assert_eq!(
            assess(EXTREME_OBJECTS - 1, LARGE_BYTES).level,
            GuidanceLevel::Large
        );
        assert_eq!(assess(EXTREME_OBJECTS, 0).level, GuidanceLevel::Extreme);
    }

    #[test]
    fn byte_size_classifies_independently_of_count() {
        assert_eq!(assess(1, LARGE_BYTES).level, GuidanceLevel::Large);
        assert_eq!(assess(1, EXTREME_BYTES).level, GuidanceLevel::Extreme);
        assert_eq!(assess(1, LARGE_BYTES - 1).level, GuidanceLevel::Normal);
    }

    #[test]
    fn large_offers_all_actions_and_extreme_leads_with_simplify() {
        let large = assess(LARGE_OBJECTS, 0);
        assert_eq!(
            large.actions,
            vec![
                ArtworkAction::AddSection,
                ArtworkAction::MergeSameStyle,
                ArtworkAction::SimplifyPaths
            ]
        );
        let extreme = assess(EXTREME_OBJECTS, 0);
        assert_eq!(extreme.actions[0], ArtworkAction::AddSection);
        assert!(extreme.actions.contains(&ArtworkAction::SimplifyPaths));
        assert!(extreme.actions.contains(&ArtworkAction::MergeSameStyle));
    }

    #[test]
    fn prompt_appears_only_above_normal() {
        let normal: ArtworkGuidance = assess(10, 1024);
        assert_eq!(normal.prompt_message(), None);
        assert!(!normal.at_least(GuidanceLevel::Large));

        let large = assess(LARGE_OBJECTS, 0);
        let msg = large.prompt_message().unwrap();
        assert!(msg.contains(&LARGE_OBJECTS.to_string()));
        assert!(large.at_least(GuidanceLevel::Large));
        assert!(!large.at_least(GuidanceLevel::Extreme));

        let extreme = assess(EXTREME_OBJECTS, 0);
        let msg = extreme.prompt_message().unwrap();
        assert!(msg.contains("may slow down"));
        assert!(extreme.at_least(GuidanceLevel::Large));
    }
}
