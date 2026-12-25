//! Text that a screen reader finds at its place.
//!
//! Text without a role is only painted. Give one to all words that stand for themselves.
//! Leave out those that a button, a row, or a note already has in its name.

use gpui_kit::{
    InteractiveElement as _, ParentElement as _, Role, SharedString, StatefulInteractiveElement,
    TestSupportExt as _, div,
};

use super::Named;
use crate::ui::number::percent;

/// The roles of elements that are nothing but text.
pub(crate) trait Spoken: StatefulInteractiveElement {
    /// These words stand here. They may say more than there is room for.
    fn spoken(self, words: impl Into<SharedString>) -> Self {
        let words = words.into();

        if words.is_empty() {
            return self;
        }

        // The name of a label is its value. Nobody hears what is set as its label.
        self.role(Role::Label).aria_value(words)
    }

    /// These words say how far the work with this `name` has got.
    fn progress(
        self,
        name: impl Into<SharedString>,
        share: f32,
        words: impl Into<SharedString>,
    ) -> Self {
        self.role(Role::ProgressIndicator)
            .aria_label(name)
            .aria_value(words)
            .aria_min_numeric_value(0.)
            .aria_max_numeric_value(100.)
            .aria_numeric_value(f64::from(percent(share)))
    }

    /// Nobody hears this, nor anything in it, because something else says the same.
    ///
    /// It needs a role before.
    fn unheard(self) -> Self {
        self.a11y_synthetic_children(|subtree| subtree.parent_node().set_hidden())
    }
}

impl<E> Spoken for E where E: StatefulInteractiveElement {}

/// One paragraph. An empty one only takes its room.
pub(crate) fn text(words: impl Into<SharedString>) -> Named {
    let words = words.into();

    div()
        .id(words.clone())
        .test_support()
        .spoken(words.clone())
        .child(words)
}
