//! Per-connection feedback from existing traffic only. No congestion probes,
//! no timers on the command path, and never wait for a control receipt here.
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Congestion {
    level: u8,
    growing: u8,
    delivery: Option<(Instant, u64)>,
    control_limited: bool,
    last_cut: Option<Instant>,
    recover_after: Option<Instant>,
}

pub(super) enum Delay {
    // A control receipt, excluding execution time on the hardware owner.
    Control(Duration),
    // Camera renewal round trip, excluding time processing the request.
    Renewal(Duration),
    // Estimated time between sending a batch and receiving its final byte.
    Delivery(Duration),
}

impl Congestion {
    pub(super) fn dataset(&self) -> &'static str {
        match self.level {
            3 => "dataset10",
            2 => "dataset15",
            _ => "dataset",
        }
    }

    pub(super) fn profile(&self) -> u8 {
        self.level.min(2)
    }

    pub(super) fn observe(&mut self, now: Instant, delay: Delay) -> bool {
        // Bias towards command traffic. One control RTT should still fit
        // comfortably inside the actor's 50 ms renewal cadence.
        let (elapsed, high, critical) = match delay {
            Delay::Control(d) => (d, 30, 80),
            Delay::Renewal(d) => (d, 60, 180),
            Delay::Delivery(d) => (d, 55, 160),
        };
        let old = (self.level, self.control_limited);
        // React to sustained queue growth before reaching the hard threshold.
        let mut rising = false;
        if let Delay::Delivery(d) = delay {
            let ms = d.as_millis() as u64;
            self.growing = match self.delivery.replace((now, ms)) {
                Some((at, last))
                    if now.saturating_duration_since(at) < Duration::from_millis(500)
                        && ms >= last.saturating_add(3) =>
                {
                    self.growing.saturating_add(1)
                }
                _ => 0,
            };
            rising = self.growing >= 3 && ms >= 22;
        }
        if rising || elapsed >= Duration::from_millis(high) {
            self.control_limited |= matches!(delay, Delay::Control(_));
            self.recover_after = Some(now + Duration::from_secs(2));
            if elapsed >= Duration::from_millis(critical) {
                self.level = 3;
            } else if self
                .last_cut
                .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(350))
            {
                self.level = (self.level + 1).min(3);
            }
            if self.level > old.0 {
                self.last_cut = Some(now);
            }
        } else if self.level > 0 {
            if elapsed >= Duration::from_millis(high / 2) {
                // A marginal sample holds the current budget. Require clean
                // camera acknowledgements to recover, even with no driving.
                self.recover_after = Some(now + Duration::from_secs(2));
            } else if matches!(delay, Delay::Renewal(_))
                && self.recover_after.is_some_and(|at| now >= at)
            {
                self.level -= 1;
                self.recover_after = Some(now + Duration::from_secs(2));
            }
        }
        if self.level == 0 {
            self.control_limited = false;
        }
        old != (self.level, self.control_limited)
    }

    // A small, reduced JPEG can spend the savings on cadence, but a
    // slow control receipt vetoes that until the link has fully recovered.
    pub(super) fn allow_priority(&self) -> bool {
        !self.control_limited && matches!(self.level, 1 | 2)
    }

    // Preserve the high-rate view. An 8 FPS minimum keeps an active AVC
    // encoder running through backoff, avoiding JPEG bursts and IDR resets.
    // Never raise a quiet tile's requested rate. Kiosk separately maintains
    // original photos at 3 FPS for every requested camera.
    pub(super) fn rate(&self, requested: u8, video: bool) -> u8 {
        let cap = match (self.level, requested >= 8) {
            (0, _) => return requested,
            (1, true) => 10,
            (1, false) => 4,
            (_, true) if video => 8,
            (2, true) => 8,
            (_, true) => 4,
            (_, false) => 3,
        };
        requested.min(cap)
    }
}

#[test]
fn queue_growth_precedes_hard_cut() {
    let mut c = Congestion::default();
    let t = Instant::now();
    for ms in [8, 14, 20, 26] {
        c.observe(t, Delay::Delivery(Duration::from_millis(ms)));
    }
    assert_eq!(c.profile(), 1);
    assert_eq!(c.dataset(), "dataset");
    c.observe(t, Delay::Control(Duration::from_millis(90)));
    assert_eq!(c.dataset(), "dataset10");
    c.observe(t + Duration::from_secs(3), Delay::Renewal(Duration::ZERO));
    assert_eq!(c.dataset(), "dataset15");
}

#[cfg(test)]
mod tests {
    use super::*;
    use Delay::*;
    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn fast_cuts_bounded_recovery_and_video_floor() {
        let start = Instant::now();
        let mut net = Congestion::default();
        assert!(!net.observe(start, Control(ms(14))));
        assert!(net.observe(start, Control(ms(30))));
        assert_eq!(
            [15, 5, 5, 3, 2].map(|fps| net.rate(fps, false)),
            [10, 4, 4, 3, 2]
        );
        assert!(!net.observe(start + ms(100), Delivery(ms(90))));
        assert!(net.observe(start + ms(360), Renewal(ms(70))));
        assert_eq!(net.rate(12, false), 8);
        assert!(net.observe(start + ms(375), Control(ms(92))));
        assert_eq!(
            [15, 5, 5, 3, 2].map(|fps| net.rate(fps, false)),
            [4, 3, 3, 3, 2]
        );
        assert_eq!(net.rate(12, true), 8);
        assert!(!net.observe(start + ms(2300), Renewal(ms(5))));
        assert!(!net.observe(start + ms(2400), Delivery(ms(34))));
        assert!(!net.observe(start + ms(4100), Renewal(ms(1))));
        for (at, expected) in [(4500, 8), (6600, 10), (8700, 15)] {
            assert!(net.observe(start + ms(at), Renewal(ms(2))));
            assert_eq!(net.rate(15, false), expected);
        }
    }

    #[test]
    fn idle_reports_have_no_budget_effect_and_one_robot_cannot_throttle_another() {
        use super::super::{wall, Hub, NAMES};
        use serde_json::json;
        let hub = Hub::default();
        let report = |ip: &str| {
            json!({"ip": ip, "epoch": "a".repeat(32),
            "binding": "test:boot:rev", "observed":wall(),
            "active":true, "healthy":[NAMES[0],NAMES[1]]})
        };
        let [one, two] = ["192.168.1.20", "192.168.1.21"].map(|ip| {
            hub.report_with_control(report(ip), ms(90));
            let link = hub
                .0
                .lock()
                .unwrap()
                .get(&ip.parse::<std::net::Ipv4Addr>().unwrap())
                .unwrap()
                .clone();
            assert_eq!(link.state.lock().unwrap().network.rate(15, false), 15);
            assert_eq!(link.rates().unwrap(), "-");
            let until = Instant::now() + ms(1500);
            {
                let mut state = link.state.lock().unwrap();
                for (feed, rate) in state.feeds.iter_mut().zip([10, 15]) {
                    feed.demand = Some((rate, until));
                    feed.h264 = true;
                }
            }
            link
        });
        hub.report_with_control(report("192.168.1.20"), ms(90));
        // The original highest rate wins AVC even under a severe cut.
        assert_eq!(
            one.subscription(true),
            Some(("front_left:4,front_bottom:8".into(), Some(1), 2, 0))
        );
        assert_eq!(two.rates().unwrap(), "front_left:10,front_bottom:15");
        hub.report_with_control(report("192.168.1.20"), Duration::ZERO);
        {
            let mut state = one.state.lock().unwrap();
            for f in &mut state.feeds {
                f.demand = None;
            }
        }
        assert_eq!(one.rates().unwrap(), "-");
        assert_eq!(one.state.lock().unwrap().network.rate(15, false), 15);
        hub.clear();
    }
}
