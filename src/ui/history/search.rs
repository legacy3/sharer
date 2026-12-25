//! What is asked of the controller: search, filter, order, and page.
//!
//! Typed text counts as asked for, even before its pause is over.
//! So everything else that loads a page applies the text first.

use std::time::Duration;

use gpui_kit::{Context, Window, component::input::InputEvent};
use sharer::history::{HistoryFilter, HistorySort, HistorySortColumn};

use super::{HistoryPage, Successor};
use crate::app::{desktop::Desktop, shell};

/// Pause after the last letter before the search starts.
const PAUSE: Duration = Duration::from_millis(180);

impl HistoryPage {
    pub(super) fn typed(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        match event {
            // Nobody types on after the last letter is gone.
            InputEvent::Change if self.search.read(cx).value().trim().is_empty() => {
                self.search(None, cx);
            }

            InputEvent::Change => {
                self.pending = Some(cx.spawn(async move |page, cx| {
                    cx.background_executor().timer(PAUSE).await;

                    // The window may be closed by now.
                    let _ = page.update(cx, |page, cx| page.search(None, cx));
                }));
                cx.notify();
            }

            InputEvent::PressEnter { .. } => {
                self.search(None, cx);
            }

            _ => {}
        }
    }

    /// Apply the text in the field, and this filter if there is one.
    ///
    /// Returns whether another page is loaded for it.
    pub(super) fn search(&mut self, filter: Option<HistoryFilter>, cx: &mut Context<Self>) -> bool {
        self.pending = None;

        let query = self.search.read(cx).value().trim().to_owned();
        let history = self.history(cx);
        let filter = filter.unwrap_or(history.filter);
        let is_answered = history.query == query
            && history.filter == filter
            && (history.is_loaded() || history.is_checking());

        if is_answered {
            return false;
        }

        self.successor = Successor::First;
        shell::act(cx, |desktop| desktop.search_history(query, filter));

        true
    }

    pub(super) fn sort_by(&mut self, column: HistorySortColumn, cx: &mut Context<Self>) {
        self.apply_pending(cx);
        self.successor = Successor::First;
        shell::act(cx, |desktop| desktop.sort_history(column));
    }

    /// Put the same column into this order. Asking for the current one changes nothing.
    pub(super) fn sort_like(&mut self, sort: HistorySort, cx: &mut Context<Self>) {
        if self.history(cx).sort != sort {
            self.sort_by(sort.column, cx);
        }
    }

    /// Go to the next page, and start at its beginning.
    pub(super) fn next_page(&mut self, cx: &mut Context<Self>) {
        // A page of the old search would be the wrong one.
        if !self.apply_pending(cx) && self.history(cx).has_next() {
            self.successor = Successor::First;
            shell::act(cx, Desktop::next_history_page);
        }
    }

    /// Go to the page before. The keyboard comes from below, so it lands at the end.
    pub(super) fn previous_page(&mut self, successor: Successor, cx: &mut Context<Self>) {
        if !self.apply_pending(cx) && self.history(cx).has_previous() {
            self.successor = successor;
            shell::act(cx, Desktop::previous_history_page);
        }
    }

    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.empty_search(window, cx);
        self.search(Some(HistoryFilter::All), cx);
        self.focus.focus(window, cx);
    }

    /// Write these words into the field and search for them at once.
    pub(super) fn search_for(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            search.set_value(words.to_owned(), window, cx);
        });
        self.search(None, cx);
    }

    /// Empty the field without asking for anything.
    pub(super) fn empty_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending = None;
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
    }

    /// Apply typed text that still waits. Returns whether another page is loaded for it.
    fn apply_pending(&mut self, cx: &mut Context<Self>) -> bool {
        self.pending.is_some() && self.search(None, cx)
    }
}
