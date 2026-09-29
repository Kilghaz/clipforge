//! Calls between controllers without re-entrancy panics.
//!
//! Controllers keep their state in `Rc<RefCell<…>>`. A native modal loop
//! (file dialog, menu tracking, a window being created) runs timers and
//! callbacks while a controller is still borrowed further down the stack;
//! a plain `borrow_mut` there panics (and aborts, because the panic
//! crosses a native frame). Cross-controller hooks use [`run_or_defer`].

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

/// Runs `f` on the state now if it is free, otherwise as soon as the
/// event loop gets back to it.
pub(crate) fn run_or_defer<T: 'static>(cell: &Rc<RefCell<T>>, f: impl FnOnce(&mut T) + 'static) {
    match cell.try_borrow_mut() {
        Ok(mut state) => f(&mut state),
        Err(_) => {
            let cell = Rc::clone(cell);
            slint::Timer::single_shot(Duration::ZERO, move || run_or_defer(&cell, f));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_cell_runs_at_once() {
        let cell = Rc::new(RefCell::new(0));
        run_or_defer(&cell, |n| *n += 1);
        assert_eq!(*cell.borrow(), 1);
    }

    #[test]
    fn a_busy_cell_does_not_panic() {
        i_slint_backend_testing::init_no_event_loop();
        let cell = Rc::new(RefCell::new(0));
        let guard = cell.borrow_mut();
        run_or_defer(&cell, |n| *n += 1);
        drop(guard);
        assert_eq!(*cell.borrow(), 0, "deferred, not lost and not a panic");
    }
}
