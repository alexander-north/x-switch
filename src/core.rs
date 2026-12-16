//! Platform-independent switching logic: when to send monitors where, and how often to retry.

use std::thread;
use std::time::{Duration, Instant};

/// Which computer the monitors should show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Pc,
    Other,
}

/// Wait after the switch arrives on this PC before touching the monitors.
const SETTLE_ARRIVED: Duration = Duration::from_millis(200);
/// Wait after the switch leaves; the hub can drop out briefly without a button press.
const SETTLE_LEFT: Duration = Duration::from_millis(500);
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
    fn should_send(&mut self, attempt: Attempt, input: Option<u8>, target: u8) -> bool {
        if !attempt.write || input == Some(target) {
            return false;
        }
        let wait = self.accepted && input.is_none();
        self.accepted = false;
        !wait
    }

    fn sent(&mut self, accepted: bool) {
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

pub trait MonitorControl: Send {
    fn input(&self) -> Option<u8>;
    fn set_input(&self, input: u8) -> bool;
}

pub struct MonitorResult {
    pub input: Option<u8>,
    /// None when no command was sent. An accepted command still needs readback.
    pub accepted: Option<bool>,
    pub read_time: Duration,
    pub pass_time: Duration,
    pub finished: Instant,
}

impl Attempt {
    /// Each connected display can write as soon as its own read finishes. Join in
    /// configuration order so missing displays and slow replies never shift results.
    pub fn run<M: MonitorControl>(
        self,
        targets: impl IntoIterator<Item = (Option<M>, u8)>,
        retries: &mut [MonitorRetry],
        active: impl Fn() -> bool + Sync,
    ) -> Vec<Option<MonitorResult>> {
        let active = &active;
        thread::scope(|scope| {
            let mut tasks = Vec::new();
            for ((monitor, target), retry) in targets.into_iter().zip(retries) {
                let task = monitor.map(|monitor| {
                    scope.spawn(move || self.run_monitor(monitor, target, retry, active))
                });
                tasks.push(task);
            }
            tasks
                .into_iter()
                .map(|task| task.and_then(|handle| handle.join().unwrap()))
                .collect()
        })
    }

    fn run_monitor(
        self,
        monitor: impl MonitorControl,
        target: u8,
        retry: &mut MonitorRetry,
        active: &impl Fn() -> bool,
    ) -> Option<MonitorResult> {
        if !active() {
            return None;
        }
        let start = Instant::now();
        let input = monitor.input();
        let read_time = start.elapsed();
        // A power transition can invalidate the pass during a blocking read.
        let accepted = if retry.should_send(self, input, target) && active() {
            let ok = monitor.set_input(target);
            retry.sent(ok);
            Some(ok)
        } else {
            None
        };
        let finished = Instant::now();
        Some(MonitorResult {
            input,
            accepted,
            read_time,
            pass_time: finished - start,
            finished,
        })
    }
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
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    struct TestMonitor<'a> {
        read: Box<dyn Fn() -> Option<u8> + Send + 'a>,
        write: Box<dyn Fn(u8) -> bool + Send + 'a>,
    }

    impl MonitorControl for TestMonitor<'_> {
        fn input(&self) -> Option<u8> {
            (self.read)()
        }

        fn set_input(&self, input: u8) -> bool {
            (self.write)(input)
        }
    }

    #[test]
    fn another_monitor_can_write_during_a_slow_read_without_reordering_results() {
        // Require overlap in either scheduling order. Timeouts only bound a broken test.
        let (started, wait_for_read) = mpsc::channel();
        let (sent, wait_for_write) = mpsc::channel();
        let slow = TestMonitor {
            read: Box::new(move || {
                started.send(()).unwrap();
                wait_for_write.recv_timeout(Duration::from_secs(5)).unwrap();
                Some(18)
            }),
            write: Box::new(|target| {
                assert_eq!(target, 15);
                true
            }),
        };
        let fast = TestMonitor {
            read: Box::new(move || {
                wait_for_read.recv_timeout(Duration::from_secs(5)).unwrap();
                Some(17)
            }),
            write: Box::new(move |target| {
                assert_eq!(target, 16);
                sent.send(()).unwrap();
                false
            }),
        };
        let attempt = Attempt {
            side: Side::Pc,
            write: true,
            first: true,
        };
        let mut retries = vec![MonitorRetry::default(); 3];
        let results = attempt.run(
            [(Some(slow), 15), (None, 15), (Some(fast), 16)],
            &mut retries,
            || true,
        );
        assert_eq!(results.len(), 3);
        assert_eq!(results[0].as_ref().unwrap().input, Some(18));
        assert_eq!(results[0].as_ref().unwrap().accepted, Some(true));
        assert!(results[1].is_none());
        assert_eq!(results[2].as_ref().unwrap().input, Some(17));
        assert_eq!(results[2].as_ref().unwrap().accepted, Some(false));
        // Only the monitor that accepted its command gets a grace pass on silence.
        assert!(!retries[0].should_send(attempt, None, 15));
        assert!(retries[1].should_send(attempt, None, 15));
        assert!(retries[2].should_send(attempt, None, 16));
    }

    #[test]
    fn power_change_during_a_read_prevents_the_pending_write() {
        let active = AtomicBool::new(true);
        let monitor = TestMonitor {
            read: Box::new(|| {
                active.store(false, Ordering::Release);
                Some(18)
            }),
            write: Box::new(|_| panic!("stale write after power change")),
        };
        let attempt = Attempt {
            side: Side::Pc,
            write: true,
            first: true,
        };
        let mut retries = [MonitorRetry::default()];
        attempt.run([(Some(monitor), 15)], &mut retries, || {
            active.load(Ordering::Acquire)
        });
        assert!(!active.load(Ordering::Acquire));
        assert!(!retries[0].accepted);
    }

    #[test]
    fn verified_inputs_and_read_only_passes_never_send_commands() {
        let attempt = Attempt {
            side: Side::Pc,
            write: true,
            first: true,
        };
        let check = Attempt {
            write: false,
            first: false,
            ..attempt
        };
        for (pass, input) in [(attempt, Some(15)), (check, Some(18)), (check, None)] {
            let monitor = TestMonitor {
                read: Box::new(move || input),
                write: Box::new(|_| panic!("unexpected write")),
            };
            let results = pass.run(
                [(Some(monitor), 15)],
                &mut [MonitorRetry::default()],
                || true,
            );
            let reading = results[0].as_ref().unwrap();
            assert_eq!(reading.input, input);
            assert_eq!(reading.accepted, None);
        }
    }

    #[test]
    fn switch_arriving_sends_monitors_to_pc_after_settling() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(true, t);
        assert_eq!(r.poll(t + ms(199)), None);
        assert_eq!(
            r.poll(t + ms(200)),
            Some(Attempt {
                side: Side::Pc,
                write: true,
                first: true
            })
        );
        assert_eq!(r.report(true, t + ms(300)), Outcome::Verified);
        assert_eq!(r.poll(t + ms(60_000)), None);
    }

    #[test]
    fn switch_leaving_sends_monitors_to_other_after_longer_settling() {
        let t = Instant::now();
        let mut r = Router::new();
        r.observe_usb(true, t);
        r.report(true, t);
        r.observe_usb(false, t + ms(5000));
        assert_eq!(r.poll(t + ms(5499)), None);
        let attempt = r.poll(t + ms(5500)).unwrap();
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
        r.observe_usb(true, t + ms(1499));
        // Nothing is due at the time the departure would have fired, and the eventual pass
        // targets this PC.
        assert_eq!(r.poll(t + ms(1500)), None);
        assert_eq!(r.poll(t + ms(1698)), None);
        assert_eq!(r.poll(t + ms(1699)).unwrap().side, Side::Pc);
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
        let attempt = r.poll(t + ms(600)).unwrap();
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
        assert_eq!(r.poll(t + ms(3599)), None);
        assert_eq!(r.poll(t + ms(3600)).unwrap().side, Side::Other);
        r.report(false, t + ms(3600));
        r.usb_error();
        assert_eq!(r.poll(t + ms(9000)), None);
        r.observe_usb(false, t + ms(9000));
        assert!(!r.poll(t + ms(9500)).unwrap().first);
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
