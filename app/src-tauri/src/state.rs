//! What the commands share (managed Tauri state).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use sluice_engine::Engine;

pub struct AppState {
    pub engine: Engine,
    pub pipe_name: String,
    pub browsers: BrowserCount,
}

/// Number of browser hosts that finished the pipe handshake.
#[derive(Debug, Clone, Default)]
pub struct BrowserCount(Arc<AtomicU32>);

impl BrowserCount {
    pub fn get(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }

    /// Counts one more connection and returns the new total.
    pub fn connected(&self) -> u32 {
        self.0.fetch_add(1, Ordering::Relaxed).saturating_add(1)
    }

    /// Counts one connection less (never below zero) and returns the new total.
    pub fn disconnected(&self) -> u32 {
        let mut current = self.0.load(Ordering::Relaxed);
        loop {
            let next = current.saturating_sub(1);
            match self
                .0
                .compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => return next,
                Err(actual) => current = actual,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_never_goes_below_zero() {
        let count = BrowserCount::default();
        assert_eq!(count.connected(), 1);
        assert_eq!(count.connected(), 2);
        assert_eq!(count.disconnected(), 1);
        assert_eq!(count.disconnected(), 0);
        assert_eq!(count.disconnected(), 0);
        assert_eq!(count.get(), 0);
    }
}
