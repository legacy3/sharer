//! Faults that end one piece of work instead of the thread that does it.

use std::panic::{AssertUnwindSafe, catch_unwind};

/// All that can be said about a panic, whose cause only a developer understands.
pub(super) const FAULT: &str = "ShareR ran into an unexpected problem. Try again.";

/// Do `work` for a background thread that has more to do afterwards.
///
/// Returns nothing if it panicked, for example inside a decoder that a broken file has confused.
/// `work` has to leave behind whatever it shares with others in a usable state.
pub(super) fn contained<T>(work: impl FnOnce() -> T) -> Option<T> {
    catch_unwind(AssertUnwindSafe(work)).ok()
}
