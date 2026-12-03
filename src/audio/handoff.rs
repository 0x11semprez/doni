//! A cell that passes one owned value between threads without locks.
//!
//! The audio callback takes the mixer state at the start of each buffer and
//! puts it back at the end. When the output device changes, the device
//! thread stops the old stream first, so the state is always back in the
//! cell, and the new stream picks it up. Taking and putting are a single
//! atomic swap each and never allocate.

use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

/// Holds at most one `T`. Whoever takes it owns it until they put it back.
#[derive(Debug)]
pub struct HandOff<T> {
    ptr: AtomicPtr<T>,
}

// SAFETY: the cell only moves a `T` between threads; it never shares a `&T`.
// Every pointer it holds came from `Box::into_raw` and is owned by exactly
// one party at a time, because `take` swaps it out atomically.
unsafe impl<T: Send> Send for HandOff<T> {}
// SAFETY: as above; `&HandOff<T>` only allows atomic take/put.
unsafe impl<T: Send> Sync for HandOff<T> {}

impl<T> HandOff<T> {
    /// Create a cell holding `value`. Allocates once, here.
    pub fn new(value: T) -> Self {
        Self {
            ptr: AtomicPtr::new(Box::into_raw(Box::new(value))),
        }
    }

    /// Take the value out, leaving the cell empty. `None` if someone else
    /// holds it.
    #[inline]
    pub fn take(&self) -> Option<Box<T>> {
        let raw = self.ptr.swap(ptr::null_mut(), Ordering::AcqRel);
        // SAFETY: a non-null pointer came from `Box::into_raw`, and the swap
        // gave this caller sole ownership of it.
        (!raw.is_null()).then(|| unsafe { Box::from_raw(raw) })
    }

    /// Put a value back into an empty cell. Hands the value back if the
    /// cell is already full, so nothing is dropped on the caller's thread
    /// by surprise.
    #[inline]
    pub fn put(&self, value: Box<T>) -> Result<(), Box<T>> {
        let raw = Box::into_raw(value);
        self.ptr
            .compare_exchange(ptr::null_mut(), raw, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            // SAFETY: the exchange failed, so `raw` was never published and
            // this caller still owns it.
            .map_err(|_| unsafe { Box::from_raw(raw) })
    }
}

impl<T> Drop for HandOff<T> {
    fn drop(&mut self) {
        drop(self.take());
    }
}

#[cfg(test)]
#[cfg_attr(coverage_nightly, coverage(off))]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn take_then_put_round_trips() {
        let cell = HandOff::new(7);
        let value = cell.take().unwrap();
        assert_eq!(*value, 7);
        assert!(cell.take().is_none());
        cell.put(value).unwrap();
        assert_eq!(*cell.take().unwrap(), 7);
    }

    #[test]
    fn put_into_full_cell_returns_value() {
        let cell = HandOff::new(1);
        let rejected = cell.put(Box::new(2)).unwrap_err();
        assert_eq!(*rejected, 2);
        assert_eq!(*cell.take().unwrap(), 1);
    }

    #[test]
    fn drop_releases_value() {
        let shared = Arc::new(());
        let cell = HandOff::new(Arc::clone(&shared));
        assert_eq!(Arc::strong_count(&shared), 2);
        drop(cell);
        assert_eq!(Arc::strong_count(&shared), 1);
    }

    #[test]
    fn value_moves_between_threads() {
        let cell = Arc::new(HandOff::new(String::from("state")));
        let worker = {
            let cell = Arc::clone(&cell);
            std::thread::spawn(move || {
                let mut value = cell.take().unwrap();
                value.push_str(" seen");
                cell.put(value).unwrap();
            })
        };
        worker.join().unwrap();
        assert_eq!(*cell.take().unwrap(), "state seen");
    }
}
