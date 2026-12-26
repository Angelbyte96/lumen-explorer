//! The files copied or cut, shared with the system clipboard.
//!
//! The frames and the system meet on a [`Board`]. The frames `publish` what
//! Lumen copied or cut and read the `news` of what another app put up; a
//! backend (`wayland_clipboard`, `x11_clipboard`, `windows_clipboard`) carries
//! both to and from the system. Neither waits for the other.
//!
//! Each selection of another app has an id from its backend, a new one with
//! every change, so that what the frames ask of one is never done to the next:
//! a waiting paste takes only the list of the selection it was pressed for, and
//! a cut is taken off only while it is still the one up.
//!
//! A backend only posts what did not come through the board: the frames already
//! know what they published there. Text Lumen copies some other way (Copy Path)
//! is posted as `Nothing`, like any app's. With no backend connected (tests, a
//! display without a clipboard) nothing is published, and Lumen's own clipboard
//! works alone.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::fs::transfer::Mode;

/// Entries copied (`Mode::Copy`) or cut (`Mode::Move`).
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub paths: Vec<PathBuf>,
    pub mode: Mode,
}

/// What another app left on the system clipboard.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// It holds files, and their list is still being read. A `Files` or a
    /// `Nothing` always follows.
    Reading,
    Files(Clip),
    /// No files: empty, text, or a list that could not be read.
    Nothing,
}

/// Whose files are on the system clipboard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Whose {
    Lumen,
    /// Another app's: the selection with this id.
    Other(u64),
}

/// What the frames want on the system clipboard.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// The user copied or cut: it always wins.
    Put(Clip),
    /// What stayed of a cut of Lumen's, while Lumen's own is still up.
    Rest(Clip),
    /// Nothing: the cut is pasted or cancelled, and is still up.
    Clear(Whose),
}

impl Order {
    /// What must still be on the clipboard for the backend to carry this out,
    /// as it knows it when it acts; `None`: nothing, it always is.
    pub fn needs(&self) -> Option<Whose> {
        match self {
            Order::Put(_) => None,
            Order::Rest(_) => Some(Whose::Lumen),
            Order::Clear(whose) => Some(*whose),
        }
    }

    /// `self` taking the place of an order not carried out yet: what stayed of
    /// a cut that never got there is still the user's to put up.
    pub fn after(self, waiting: Option<&Order>) -> Order {
        match (waiting, self) {
            (Some(Order::Put(_)), Order::Rest(clip)) => Order::Put(clip),
            (_, order) => order,
        }
    }
}

type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Default)]
struct State {
    /// How to wake the connected backend; `None` with no backend.
    wake: Option<Wake>,
    /// Not taken by the backend yet; a newer one replaces it.
    order: Option<Order>,
    /// Not seen by the frames yet; newer ones replace it.
    news: Option<(u64, Content)>,
    /// The last word was `Reading`, of this selection: the frames are owed how
    /// it ended.
    reading: Option<u64>,
}

/// Where the frames and the backend leave word for each other. Clones share it.
#[derive(Clone, Default)]
pub struct Board(Arc<Mutex<State>>);

impl Board {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // The frames' side.

    /// Puts `order` up for the backend. A `Put` voids the news from before it:
    /// what the user does last wins. The others keep them, as what they act on
    /// may be gone already.
    pub fn publish(&self, order: Order) {
        let wake = {
            let mut state = self.state();
            let Some(wake) = state.wake.clone() else { return };
            let order = order.after(state.order.as_ref());
            if order.needs().is_none() {
                state.news = None;
                state.reading = None;
            }
            state.order = Some(order);
            wake
        };
        // Without the lock: the backend may answer at once.
        wake();
    }

    /// What another app put up since the last call, if anything, with the id of
    /// that selection.
    pub fn news(&self) -> Option<(u64, Content)> {
        self.state().news.take()
    }

    // The backend's side.

    /// A backend is up. `wake` is called, from a frame, after each order: it
    /// must not block.
    pub fn connect(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.state().wake = Some(Arc::new(wake));
    }

    /// The backend is gone: Lumen's own clipboard works alone from here. A list
    /// it was still reading ends as `Nothing`.
    pub fn disconnect(&self) {
        let mut state = self.state();
        let news = state.reading.map(|id| (id, Content::Nothing));
        *state = State { news, ..State::default() };
    }

    /// The order to carry out, once.
    pub fn take_order(&self) -> Option<Order> {
        self.state().order.take()
    }

    /// Tells the frames what selection `id` of another app holds; the backend
    /// then asks for a repaint. Refused (`false`) while a `Put` waits: it is
    /// newer.
    pub fn post(&self, id: u64, content: Content) -> bool {
        let mut state = self.state();
        if state.wake.is_none() || matches!(state.order, Some(Order::Put(_))) {
            return false;
        }
        state.reading = (content == Content::Reading).then_some(id);
        state.news = Some((id, content));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn clip(path: &str) -> Clip {
        Clip { paths: vec![path.into()], mode: Mode::Copy }
    }

    fn put(path: &str) -> Order {
        Order::Put(clip(path))
    }

    fn connected() -> Board {
        let board = Board::default();
        board.connect(|| {});
        board
    }

    /// The orders that act only on what is still up.
    fn conditional() -> [Order; 3] {
        [Order::Rest(clip("/r")), Order::Clear(Whose::Lumen), Order::Clear(Whose::Other(1))]
    }

    #[test]
    fn with_no_backend_nothing_is_published_or_told() {
        let board = Board::default();
        board.publish(put("/a"));
        assert_eq!(board.take_order(), None);
        assert!(!board.post(1, Content::Nothing));
        assert_eq!(board.news(), None);
    }

    #[test]
    fn an_order_wakes_the_backend_and_is_taken_once_the_newest_winning() {
        let (board, woken) = (Board::default(), Arc::new(AtomicUsize::new(0)));
        let count = woken.clone();
        board.connect(move || {
            count.fetch_add(1, Ordering::Relaxed);
        });
        board.publish(put("/a"));
        board.publish(put("/b"));
        assert_eq!(woken.load(Ordering::Relaxed), 2);
        assert_eq!(board.take_order(), Some(put("/b")));
        assert_eq!(board.take_order(), None);
    }

    #[test]
    fn what_the_user_copies_last_wins_over_news_from_before_it() {
        let board = connected();
        assert!(board.post(1, Content::Nothing));
        board.publish(put("/a"));
        assert_eq!(board.news(), None, "told before the order");
        assert!(!board.post(2, Content::Nothing), "seen before the order was carried out");
        board.take_order();
        assert!(board.post(2, Content::Reading));
        assert_eq!(board.news(), Some((2, Content::Reading)));
        assert_eq!(board.news(), None, "once");
    }

    #[test]
    fn a_newer_copy_is_still_told_around_an_order_that_may_not_act() {
        for order in conditional() {
            let board = connected();
            assert!(board.post(2, Content::Reading));
            board.publish(order.clone());
            assert_eq!(board.news(), Some((2, Content::Reading)), "from before {order:?}");
            assert!(board.post(3, Content::Nothing), "while {order:?} waits");
            assert_eq!(board.news(), Some((3, Content::Nothing)));
        }
    }

    #[test]
    fn what_stayed_of_a_cut_not_put_up_yet_is_put_up_instead() {
        let board = connected();
        board.publish(put("/a"));
        board.publish(Order::Rest(clip("/r")));
        assert_eq!(board.take_order(), Some(put("/r")));
        board.publish(Order::Rest(clip("/r")));
        assert_eq!(board.take_order(), Some(Order::Rest(clip("/r"))), "it was up");
        board.publish(put("/a"));
        board.publish(Order::Clear(Whose::Lumen));
        assert_eq!(board.take_order(), Some(Order::Clear(Whose::Lumen)));
    }

    #[test]
    fn only_a_put_acts_whatever_is_on_the_clipboard() {
        assert_eq!(put("/a").needs(), None);
        assert_eq!(conditional().map(|order| order.needs()), [Some(Whose::Lumen), Some(Whose::Lumen), Some(Whose::Other(1))]);
    }

    #[test]
    fn a_backend_that_goes_while_it_reads_ends_the_reading() {
        let board = connected();
        board.post(7, Content::Reading);
        assert_eq!(board.news(), Some((7, Content::Reading)));
        board.disconnect();
        assert_eq!(board.news(), Some((7, Content::Nothing)), "a paste waits for it");
        assert_eq!(board.news(), None);
    }

    #[test]
    fn a_backend_that_goes_leaves_nothing_behind() {
        let board = connected();
        board.publish(put("/a"));
        board.disconnect();
        assert_eq!(board.take_order(), None);
        assert!(!board.post(1, Content::Nothing));
    }
}
