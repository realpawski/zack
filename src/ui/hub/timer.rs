//! The countdown behind the timer page.

use std::time::{Duration, Instant};

/// A countdown that knows its state without anybody counting.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Countdown {
    left: Duration,
    since: Option<Instant>,
    pub active: bool,
}
impl Default for Countdown {
    fn default() -> Self {
        Countdown { left: Duration::from_secs(25 * 60), since: None, active: false }
    }
}
impl Countdown {
    pub fn left(&self) -> Duration {
        self.left.saturating_sub(self.since.map_or(Duration::ZERO, |s| s.elapsed()))
    }
    pub fn running(&self) -> bool {
        self.since.is_some()
    }
    pub fn over(&self) -> bool {
        self.running() && self.left().is_zero()
    }
    pub fn start_at(d: Duration) -> Countdown {
        Countdown { left: d, ..Default::default() }
    }
    pub fn set(&mut self, d: Duration) {
        *self = Countdown { left: d.min(Duration::from_secs(99 * 60)), since: self.since.map(|_| Instant::now()), active: self.active };
    }
    pub fn toggle(&mut self) {
        if self.running() {
            (self.left, self.since) = (self.left(), None);
        } else if !self.left.is_zero() {
            (self.since, self.active) = (Some(Instant::now()), true);
        }
    }
    /// "24:57"; rounds up, so a fresh timer shows its full time.
    pub fn text(&self) -> String {
        let s = self.left().as_millis().div_ceil(1000);
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn countdown() {
        let mut c = Countdown::default();
        assert_eq!(c.text(), "25:00");
        c.toggle();
        assert!(c.running() && c.active && !c.over());
        c.toggle();
        assert!(!c.running() && c.left() > Duration::from_secs(1499));
        c = Countdown { left: Duration::ZERO, since: Some(Instant::now()), active: true };
        assert!(c.over());
        assert_eq!(c.text(), "00:00");
    }
}
