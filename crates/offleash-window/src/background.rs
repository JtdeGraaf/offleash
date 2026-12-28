//! Keeps slow work away from the thread that draws the window.

use std::future::{Future, pending};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use async_channel::{Sender, bounded, unbounded};
use gpui_kit::{App, AppContext, Subscription, Task};
use offleash_core::screen_thread::run_slow_work;

/// How long to wait before something that failed is tried again.
pub const TIME_UNTIL_RETRY: Duration = Duration::from_secs(2);

/// For work that stands on its own, such as reading a file.
pub fn run_in_background<T: Send + 'static>(
    cx: &impl AppContext,
    work: impl FnOnce() -> T + Send + 'static,
) -> Task<T> {
    #[expect(clippy::disallowed_methods, reason = "this is what to use instead")]
    cx.background_spawn(async move { run_slow_work(work) })
}

/// How much the stores still have to do.
static WORK_LEFT: Mutex<usize> = Mutex::new(0);
static WORK_DONE: Condvar = Condvar::new();

/// Counts one piece of work, until it is done or can't be done any more.
struct CountedWork;

impl CountedWork {
    fn new() -> Self {
        *WORK_LEFT.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Self
    }
}

impl Drop for CountedWork {
    fn drop(&mut self) {
        *WORK_LEFT.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        WORK_DONE.notify_all();
    }
}

/// The window library only waits for a moment when it stops. Stopping a game and deleting its copy takes longer.
pub fn finish_last_work(longest: Duration) {
    let left = WORK_LEFT.lock().unwrap_or_else(PoisonError::into_inner);
    // What is not done by then stays behind, and is deleted after a while.
    drop(WORK_DONE.wait_timeout_while(left, longest, |left| *left > 0));
}

type Work<S> = Box<dyn FnOnce(&mut S) + Send>;

/// Something slow, such as a database, that does one thing after the other. It finishes what it was asked, also when
/// nobody looks at the answer any more.
pub struct BackgroundStore<S> {
    asked: Sender<Work<S>>,
    _finish_before_quitting: Subscription,
}

impl<S: Send + 'static> BackgroundStore<S> {
    pub fn new(mut store: S, cx: &App) -> Self {
        let (asked, works) = unbounded::<Work<S>>();
        #[expect(clippy::disallowed_methods, reason = "this is what to use instead")]
        cx.background_spawn(async move {
            while let Ok(work) = works.recv().await {
                run_slow_work(|| work(&mut store));
            }
        })
        .detach();

        let last_asked = asked.downgrade();
        let finish_before_quitting = cx.on_app_quit(move |_| {
            let is_done = last_asked.upgrade().map(|asked| ask(&asked, |_| ()));
            async {
                if let Some(is_done) = is_done {
                    is_done.await;
                }
            }
        });
        Self {
            asked,
            _finish_before_quitting: finish_before_quitting,
        }
    }

    /// The work is done even when the answer is dropped.
    pub fn run<T, W>(&self, work: W) -> impl Future<Output = T> + use<S, T, W>
    where
        T: Send + 'static,
        W: FnOnce(&mut S) -> T + Send + 'static,
    {
        ask(&self.asked, work)
    }
}

fn ask<S, T, W>(asked: &Sender<Work<S>>, work: W) -> impl Future<Output = T> + use<S, T, W>
where
    T: Send + 'static,
    W: FnOnce(&mut S) -> T + Send + 'static,
{
    let (answer, answered) = bounded(1);
    let counted = CountedWork::new();
    let work = move |store: &mut S| {
        let _counted = counted;
        // Nobody has to wait for the answer.
        let _ = answer.try_send(work(store));
    };
    // This only fails when the program is stopping.
    let _ = asked.try_send(Box::new(work));
    async move {
        match answered.recv().await {
            Ok(answer) => answer,
            // The program is stopping.
            Err(_) => pending().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;

    #[gpui_kit::test]
    fn a_store_does_everything_in_order_also_after_it_is_dropped(cx: &mut TestAppContext) {
        let (sender, done) = unbounded();
        let store = cx.update(|cx| BackgroundStore::new(Vec::new(), cx));

        for number in 1..=3 {
            let sender = sender.clone();
            drop(store.run(move |numbers| {
                numbers.push(number);
                sender.try_send(numbers.clone()).unwrap();
            }));
        }
        drop(store);
        cx.run_until_parked();

        let done: Vec<Vec<i32>> = std::iter::from_fn(|| done.try_recv().ok()).collect();
        assert_eq!(done, [vec![1], vec![1, 2], vec![1, 2, 3]]);
    }
}
