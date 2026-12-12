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
const ATTEMPTS: u8 = 6;
const EARLY_CHECK: Duration = Duration::from_millis(1200);

/// An accepted write may temporarily silence DDC. Give it one normal retry
/// interval to recover. A definite wrong input or a failed write can retry sooner.
#[derive(Debug, Default, Clone)]
pub struct MonitorRetry {
    accepted: bool,
}

impl MonitorRetry {
    pub fn should_send(&mut self, attempt: Attempt, input: Option<u8>, target: u8) -> bool {
        if !attempt.write || input == Some(target) {
            return false;
        }
        let wait = self.accepted && input.is_none();
        self.accepted = false;
        !wait
    }

    pub fn sent(&mut self, accepted: bool) {
        self.accepted = accepted;
    }
}

/// One pass over the monitors that the caller should perform now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attempt {
    pub side: Side,
    /// The early check and final pass only read back.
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
    manual: bool,
}

impl Router {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed the latest USB reading. A change of state starts a switch after a settling delay.
    pub fn observe_usb(&mut self, present: bool, now: Instant) {
        let settled = now + if present { SETTLE_ARRIVED } else { SETTLE_LEFT };
        if self.usb_present == Some(present) {
            // Recovering from an error must not replenish the retry budget.
            if self.remaining > 0 && self.due.is_none() {
                self.due = Some(settled);
            }
            return;
        }
        if self.manual && self.usb_present.is_none() && self.remaining > 0 {
            // The first reliable sample establishes a baseline, not a change.
            self.usb_present = Some(present);
            self.seen_on_pc |= present;
            return;
        }
        self.usb_present = Some(present);
        self.seen_on_pc |= present;
        // If the switch has never been seen here, its absence says nothing about where the
        // monitors belong (it may simply be unplugged), so leave them alone.
        if self.seen_on_pc {
            self.start(if present { Side::Pc } else { Side::Other }, settled);
        } else {
            self.remaining = 0;
        }
    }

    /// Pause pending automatic work until a successful reading starts a new settling period.
    pub fn usb_error(&mut self) {
        if !self.manual {
            self.due = None;
        }
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.due.filter(|_| self.remaining > 0)
    }

    /// Start a switch requested from the menu, regardless of where the USB switch is.
    pub fn request(&mut self, side: Side, now: Instant) {
        self.start(side, now);
        self.manual = true;
    }

    fn start(&mut self, side: Side, due: Instant) {
        self.manual = false;
        self.target = Some(side);
        self.remaining = ATTEMPTS;
        self.due = Some(due);
    }

    /// The pass to perform now, if one is due. Follow it with [`Router::report`].
    pub fn poll(&self, now: Instant) -> Option<Attempt> {
        let (side, due) = (self.target?, self.due?);
        (self.remaining > 0 && now >= due).then_some(Attempt {
            side,
            write: self.remaining > 1 && self.remaining != ATTEMPTS - 1,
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
        self.due = Some(
            now + match self.remaining {
                n if n == ATTEMPTS - 1 => EARLY_CHECK,
                n if n == ATTEMPTS - 2 => RETRY_GAP - EARLY_CHECK,
                _ => RETRY_GAP,
            },
        );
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
            assert_eq!(attempt.write, pass != 2 && pass < ATTEMPTS);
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
            if pass < ATTEMPTS {
                now = r.next_due().unwrap();
                assert_eq!(r.poll(now - ms(1)), None);
            }
        }
        assert_eq!(writes, 4);
        assert_eq!(now, t + ms(10_000));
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
    fn failed_usb_sample_blocks_automatic_but_not_manual_attempts() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(true, t);
        r.observe_usb(false, t + ms(400));
        r.usb_error();
        assert_eq!(r.poll(t + ms(3000)), None);
        assert_eq!(r.next_due(), None);
        r.observe_usb(false, t + ms(3100));
        assert_eq!(r.poll(t + ms(5000)), None);
        assert_eq!(r.poll(t + ms(5100)).unwrap().side, Side::Other);
        r.report(false, t + ms(5100));
        r.usb_error();
        assert_eq!(r.poll(t + ms(9000)), None);
        r.observe_usb(false, t + ms(9000));
        assert!(!r.poll(t + ms(11000)).unwrap().first);
        r.request(Side::Pc, t + ms(11100));
        r.usb_error();
        assert_eq!(r.poll(t + ms(11100)).unwrap().side, Side::Pc);
    }

    #[test]
    fn early_check_never_rewrites_and_silent_monitor_gets_a_grace_pass() {
        let t = Instant::now();
        let mut r = Router::new();
        let mut retry = MonitorRetry::default();
        r.request(Side::Pc, t);
        let attempt = r.poll(t).unwrap();
        assert!(retry.should_send(attempt, None, 15));
        retry.sent(true);
        r.report(false, t);
        let early = r.poll(t + ms(1200)).unwrap();
        assert!(!retry.should_send(early, Some(18), 15));
        r.report(false, t + ms(1200));
        let normal = r.poll(t + ms(2500)).unwrap();
        assert!(!retry.should_send(normal, None, 15));
        assert!(retry.should_send(normal, None, 15));
        retry.sent(false);
        assert!(retry.should_send(normal, None, 15));
        retry.sent(true);
        assert!(retry.should_send(normal, Some(18), 15));
        assert!(!retry.should_send(normal, Some(15), 15));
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
