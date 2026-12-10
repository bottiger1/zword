//! The fork revision: the one number that decides whether a stored result
//! is current.
//!
//! Everything the store derives from a binary is keyed on it: function
//! graphs, indexes, sweep plans and their results, decompilations and the
//! callee answers recorded with them, class records. A result written by a
//! build of another revision is never found as current; it is made again.
//! Bump the number in every commit that changes what is stored for some
//! input (text, statuses, graphs, names, ids), and only then. A behaviour
//! change needs nothing else: no new profile, layer, analyzer version or
//! sweep key. The input snapshots and user data (annotations, applied
//! library signatures, stated types) are not keyed on it.
//!
//! A result found by name rather than through a keyed manifest (the
//! managed-code per-method results and sweep pointers) carries the
//! revision in its name ([`file_tag`]); renaming such a file is a change of
//! what is stored, and bumps the revision too. Files of other revisions
//! stay in the store unread; removing a binary's object directory or the
//! store reclaims them.

/// The revision as a string literal, for `concat!`.
#[macro_export]
macro_rules! fork_revision {
    () => {
        "fork/122"
    };
}

/// Revision of this fork's stored output.
pub const FORK_REVISION: &str = fork_revision!();

/// `name` (a stored version or profile string) with the revision appended.
#[macro_export]
macro_rules! with_fork_revision {
    ($name:expr) => {
        concat!($name, "+", $crate::fork_revision!())
    };
}

/// Whether a stored version or profile string names this build's
/// revision ([`with_fork_revision!`]).
pub fn is_current(name: &str) -> bool {
    name.ends_with(with_fork_revision!(""))
}

/// [`FORK_REVISION`] as file names carry it (`fork114` for `fork/114`), for
/// results found by name rather than through a keyed manifest.
pub fn file_tag() -> &'static str {
    static TAG: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TAG.get_or_init(|| FORK_REVISION.replace('/', ""))
}

/// A stored file or record that another build wrote: never current, so
/// readers treat it as absent and make it again.
#[derive(Debug)]
pub struct OtherBuild;

impl std::fmt::Display for OtherBuild {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("written by another build (fork revision)")
    }
}

impl std::error::Error for OtherBuild {}

#[cfg(test)]
mod tests {
    /// The one pin a revision bump moves: the revision, and the form a
    /// stored version string takes with it. Stored ids in other tests are
    /// computed from the revision, not pinned.
    #[test]
    fn the_revision_and_its_key_form_are_pinned() {
        assert_eq!(super::FORK_REVISION, "fork/122");
        assert_eq!(
            with_fork_revision!("function-index-v6"),
            "function-index-v6+fork/122"
        );
        assert!(super::is_current(with_fork_revision!("x")));
        assert!(!super::is_current("x+fork/0"));
        assert_eq!(super::file_tag(), super::FORK_REVISION.replace('/', ""));
    }
}
