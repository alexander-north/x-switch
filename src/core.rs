//! Platform-independent switching logic: when to send monitors where, and how often to retry.

use std::time::{Duration, Instant};

/// Which computer the monitors should show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Pc,
    Other,
}

/// Wait after the switch arrives on this PC before touching the monitors.
const SETTLE_ARRIVED: Duration = Duration::from_millis(1200);
/// Wait after the switch leaves; the hub can drop out briefly without a button press.
const SETTLE_LEFT: Duration = Duration::from_millis(2000);
/// Pause between attempts, long enough for a monitor to finish changing input.
const RETRY_GAP: Duration = Duration::from_millis(2500);
/// Attempts per switch. The last one only reads back, so a slow monitor can still verify.
const ATTEMPTS: u8 = 5;

/// One pass over the monitors that the caller should perform now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub side: Side,
    /// False on the final pass: read the inputs back but send nothing.
    pub write: bool,
    /// True on the first pass of a switch.
    pub first: bool,
}

/// What a finished pass means for the switch in progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Verified,
    Retrying,
    GaveUp,
}

#[derive(Debug, Default)]
pub struct Router {
    usb_present: Option<bool>,
    seen_on_pc: bool,
    target: Option<Side>,
    remaining: u8,
    due: Option<Instant>,
}

impl Router {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the latest USB reading. A change of state starts a switch after a settling delay.
    pub fn observe_usb(&mut self, present: bool, now: Instant) {
        if self.usb_present == Some(present) {
            return;
        }
        self.usb_present = Some(present);
        self.seen_on_pc |= present;
        // If the switch has never been seen here, its absence says nothing about where the
        // monitors belong (it may simply be unplugged), so leave them alone.
        if self.seen_on_pc {
            self.start(
                if present { Side::Pc } else { Side::Other },
                now + if present { SETTLE_ARRIVED } else { SETTLE_LEFT },
            );
        } else {
            self.remaining = 0;
        }
    }

    /// Start a switch requested from the menu, regardless of where the USB switch is.
    pub fn request(&mut self, side: Side, now: Instant) {
        self.start(side, now);
    }

    fn start(&mut self, side: Side, due: Instant) {
        self.target = Some(side);
        self.remaining = ATTEMPTS;
        self.due = Some(due);
    }

    /// The pass to perform now, if one is due. Follow it with [`Router::report`].
    pub fn poll(&self, now: Instant) -> Option<Attempt> {
        let (side, due) = (self.target?, self.due?);
        (self.remaining > 0 && now >= due).then_some(Attempt {
            side,
            write: self.remaining > 1,
            first: self.remaining == ATTEMPTS,
        })
    }

    /// Record whether the last pass found every monitor on its target input.
    pub fn report(&mut self, verified: bool, now: Instant) -> Outcome {
        if verified {
            self.remaining = 0;
            return Outcome::Verified;
        }
        self.remaining = self.remaining.saturating_sub(1);
        self.due = Some(now + RETRY_GAP);
        if self.remaining == 0 {
            Outcome::GaveUp
        } else {
            Outcome::Retrying
        }
    }

    /// Where the USB switch was last seen: `Some(true)` when it is on this PC.
    pub fn usb_present(&self) -> Option<bool> {
        self.usb_present
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn switch_arriving_sends_monitors_to_pc_after_settling() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(true, t);
        assert_eq!(r.poll(t + ms(1100)), None);
        assert_eq!(
            r.poll(t + ms(1200)),
            Some(Attempt {
                side: Side::Pc,
                write: true,
                first: true
            })
        );
        assert_eq!(r.report(true, t + ms(1300)), Outcome::Verified);
        assert_eq!(r.poll(t + ms(60_000)), None);
    }

    #[test]
    fn switch_leaving_sends_monitors_to_other_after_longer_settling() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(true, t);
        r.report(true, t);
        r.observe_usb(false, t + ms(5000));
        assert_eq!(r.poll(t + ms(6900)), None);
        let attempt = r.poll(t + ms(7000)).unwrap();
        assert_eq!(attempt.side, Side::Other);
        assert!(attempt.write && attempt.first);
    }

    #[test]
    fn absent_switch_at_startup_leaves_monitors_alone() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(false, t);
        assert_eq!(r.poll(t + ms(60_000)), None);
        assert_eq!(r.usb_present(), Some(false));
    }

    #[test]
    fn brief_dropout_is_cancelled_by_the_hub_returning() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(true, t);
        r.report(true, t);
        r.observe_usb(false, t + ms(1000));
        r.observe_usb(true, t + ms(1500));
        // Nothing is due at the time the departure would have fired, and the eventual pass
        // targets this PC.
        assert_eq!(r.poll(t + ms(2600)), None);
        assert_eq!(r.poll(t + ms(2700)).unwrap().side, Side::Pc);
    }

    #[test]
    fn retries_then_reads_back_once_and_gives_up() {
        let t = Instant::now();
        let mut r = Router::new();
        r.request(Side::Other, t);
        let mut now = t;
        let mut writes = 0;
        for pass in 1..=ATTEMPTS {
            let attempt = r.poll(now).expect("a pass is due");
            assert_eq!(attempt.first, pass == 1);
            assert_eq!(attempt.write, pass < ATTEMPTS);
            writes += u8::from(attempt.write);
            let outcome = r.report(false, now);
            assert_eq!(
                outcome,
                if pass == ATTEMPTS {
                    Outcome::GaveUp
                } else {
                    Outcome::Retrying
                }
            );
            assert_eq!(r.poll(now + RETRY_GAP - ms(1)), None);
            now += RETRY_GAP;
        }
        assert_eq!(writes, ATTEMPTS - 1);
        assert_eq!(r.poll(now + ms(60_000)), None);
    }

    #[test]
    fn manual_request_runs_immediately_and_usb_change_overrides_it() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(true, t);
        r.report(true, t);
        r.request(Side::Other, t + ms(100));
        assert_eq!(r.poll(t + ms(100)).unwrap().side, Side::Other);
        r.report(false, t + ms(200));
        r.observe_usb(false, t + ms(300));
        r.observe_usb(true, t + ms(400));
        let attempt = r.poll(t + ms(1600)).unwrap();
        assert_eq!(attempt.side, Side::Pc);
        assert!(attempt.first);
    }

    #[test]
    fn repeated_identical_readings_do_not_restart_a_finished_switch() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(true, t);
        r.report(true, t + ms(1200));
        r.observe_usb(true, t + ms(2000));
        assert_eq!(r.poll(t + ms(10_000)), None);
    }
}
