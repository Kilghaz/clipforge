//! Tests against the real Slint UI, in one test binary: every binary that
//! includes the UI costs about 1 GB of build cache and a long link, so the
//! interaction tests, the accessibility lint and the (manual) UI timing
//! share this one.
//!
//! - `interaction`: pointer and key events against the real windows.
//! - `accessibility`: every interactive element has a name.
//! - `perf`: timing against the PLAN.md budgets, run by hand:
//!   `cargo nextest run --release -p clipforge-app --test ui --run-ignored all --no-capture -E 'test(/^perf::/)'`

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    clippy::cast_precision_loss
)]

mod ui {
    #![allow(
        // Generated with element debug info (debug builds) it contains
        // `todo!()` in paths the app never takes.
        clippy::todo,
        unreachable_pub,
        clippy::all,
        clippy::pedantic,
        clippy::nursery,
        unused,
        missing_debug_implementations,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic
    )]
    slint::include_modules!();
}

mod support;

mod accessibility;
mod framing;
mod interaction;
mod library_dialogs;
mod monitor;
mod perf;
mod retouch;
mod timeline_nav;
mod transform;
