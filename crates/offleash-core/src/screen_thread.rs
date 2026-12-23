//! Git, the database and files can take a second or more, so they stay off the thread that draws the window.

use std::cell::Cell;
use std::marker::PhantomData;

thread_local! {
    static HAS_TO_BE_FAST: Cell<bool> = const { Cell::new(false) };
}

/// While this exists, slow work on this thread is a mistake. A debug build and the tests stop at it.
pub struct ScreenThread {
    /// It belongs to the thread that made it.
    _stays_here: PhantomData<*const ()>,
}

impl ScreenThread {
    pub fn begin() -> Self {
        HAS_TO_BE_FAST.set(true);
        Self {
            _stays_here: PhantomData,
        }
    }
}

impl Drop for ScreenThread {
    fn drop(&mut self) {
        HAS_TO_BE_FAST.set(false);
    }
}

/// Runs work that nobody waits for. Tests do that on the same thread as the drawing.
pub fn run_slow_work<T>(work: impl FnOnce() -> T) -> T {
    /// Also after a panic, which a test can catch.
    struct PutBack(bool);
    impl Drop for PutBack {
        fn drop(&mut self) {
            HAS_TO_BE_FAST.set(self.0);
        }
    }
    let _put_back = PutBack(HAS_TO_BE_FAST.replace(false));
    work()
}

/// Everything slow in the core calls this first.
#[track_caller]
pub(crate) fn expect_slow_work_allowed() {
    debug_assert!(
        !HAS_TO_BE_FAST.get(),
        "slow work on the thread that draws the window, which freezes it"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_work_is_fine_away_from_the_screen() {
        expect_slow_work_allowed();
        let _screen = ScreenThread::begin();

        assert_eq!(
            run_slow_work(|| {
                expect_slow_work_allowed();
                1
            }),
            1
        );
    }

    #[test]
    #[should_panic(expected = "slow work on the thread that draws the window")]
    fn slow_work_on_the_screen_thread_stops_the_program() {
        let _screen = ScreenThread::begin();
        run_slow_work(|| ());

        expect_slow_work_allowed();
    }
}
