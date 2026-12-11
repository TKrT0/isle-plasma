//! Wall-clock access for everything that renders a time or a date.
//!
//! Production code always reads the real local time. Tests can freeze the clock on
//! the current thread so rendered snapshots (clock, calendar, reset countdowns) are
//! deterministic.

use chrono::{DateTime, Local, Utc};
use std::cell::Cell;

thread_local! {
    static FROZEN: Cell<Option<DateTime<Local>>> = const { Cell::new(None) };
}

/// Current local time (or the frozen time on this thread, in tests).
pub fn now() -> DateTime<Local> {
    FROZEN.with(Cell::get).unwrap_or_else(Local::now)
}

/// Current UTC time, consistent with [`now`].
pub fn now_utc() -> DateTime<Utc> {
    now().with_timezone(&Utc)
}

/// Freezes [`now`] on the current thread; `None` returns to the real clock.
pub fn freeze(at: Option<DateTime<Local>>) {
    FROZEN.with(|f| f.set(at));
}
