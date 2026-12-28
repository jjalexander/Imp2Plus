//! Global state. The game creates and uses all its windows on one thread, and so does this DLL.

use core::cell::Cell;
use core::ops::Deref;

/// State that belongs to the game's main thread.
///
/// Hooks can run on other threads, so they check `on_main()` before they touch any of it.
pub struct MainThread<T>(T);

// SAFETY: only the main thread uses the contents, see above. The two exceptions, `EXE` and
// `MAIN_THREAD`, are written once, before any hook is installed.
unsafe impl<T> Sync for MainThread<T> {}

impl<T> MainThread<T> {
    pub const fn new(value: T) -> Self {
        Self(value)
    }
}

impl<T> Deref for MainThread<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

/// A plain value that belongs to the main thread.
pub struct Global<T>(MainThread<Cell<T>>);

impl<T: Copy> Global<T> {
    pub const fn new(value: T) -> Self {
        Self(MainThread::new(Cell::new(value)))
    }

    pub fn get(&self) -> T {
        self.0.get()
    }

    pub fn set(&self, value: T) {
        self.0.set(value);
    }
}
