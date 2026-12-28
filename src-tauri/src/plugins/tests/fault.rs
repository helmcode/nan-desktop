//! Makes the file operations of [`crate::plugins::disk`] fail in this thread.

use std::cell::Cell;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// Operation `.0` fails, and also operation `.1`, which may be one that
    /// undoes the first.
    Fails(usize, usize),
    /// The app dies at operation `.0`: nothing after it runs.
    Dies(usize),
}

struct Died;

thread_local! {
    static FAULT: Cell<Option<Fault>> = const { Cell::new(None) };
    static DONE: Cell<usize> = const { Cell::new(0) };
}

pub fn check() -> io::Result<()> {
    let n = DONE.replace(DONE.get() + 1);
    match FAULT.get() {
        Some(Fault::Fails(first, second)) if n == first || n == second => {
            Err(io::Error::other("injected"))
        }
        Some(Fault::Dies(at)) if n == at => resume_unwind(Box::new(Died)),
        _ => Ok(()),
    }
}

/// Run `work` with `fault`. Returns its result, if it got to the end, and how
/// many operations there were.
pub fn with<T>(fault: Fault, work: impl FnOnce() -> T) -> (Option<T>, usize) {
    DONE.set(0);
    FAULT.set(Some(fault));
    let result = catch_unwind(AssertUnwindSafe(work));
    FAULT.set(None);
    match result {
        Ok(result) => (Some(result), DONE.get()),
        Err(died) if died.is::<Died>() => (None, DONE.get()),
        Err(panic) => resume_unwind(panic),
    }
}
