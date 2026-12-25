//! Messages with a number, so that the same words can be news twice.
//!
//! The interface shows a message once, and knows the number of the last one.
//! A message without a new number would never be seen.
//! So the state holds messages as [`Told`], and only a [`Teller`] can make one.

use std::ops::Deref;

/// Counts the messages of one controller.
#[derive(Debug, Default)]
pub(super) struct Teller {
    last: u64,
}

impl Teller {
    /// Make news of `words`, even if the same was told before.
    pub(super) const fn tell<T>(&mut self, words: T) -> Told<T> {
        self.last = self.last.wrapping_add(1);

        Told {
            serial: self.last,
            is_recalled: false,
            words,
        }
    }
}

/// Something that the user has been told, or is about to be.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Told<T> {
    serial: u64,
    is_recalled: bool,
    words: T,
}

impl<T> Told<T> {
    /// Differs from the number of every other message.
    pub(crate) const fn serial(&self) -> u64 {
        self.serial
    }

    /// Correct the message, or add to it. Whoever has read it is not told again.
    pub(crate) fn amend(&mut self, change: impl FnOnce(&mut T)) {
        self.is_recalled = false;
        change(&mut self.words);
    }

    /// Let an older message stand here again. Nothing new has happened.
    pub(crate) fn recall(&mut self, words: T)
    where
        T: PartialEq,
    {
        // It may be the one that stands here already, and not everybody has read it yet.
        if self.words != words {
            self.is_recalled = true;
            self.words = words;
        }
    }

    /// Whether these words were told at their time, and only stand here again.
    pub(crate) const fn is_recalled(&self) -> bool {
        self.is_recalled
    }
}

impl<T> Deref for Told<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.words
    }
}
