//! The wall clock's tick. Only views that show the time read it, so only their windows repaint.

use std::time::Duration;

use gpui::Context;

/// Notifies its readers at the start of every second.
pub struct Clock;

impl Clock {
    /// Starts ticking.
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                let now = jiff::Zoned::now();
                let to_next_second = 1_000_000_000 - now.subsec_nanosecond().unsigned_abs();
                cx.background_executor()
                    .timer(Duration::from_nanos(to_next_second.into()))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self
    }
}
