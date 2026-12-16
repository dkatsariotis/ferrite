//! Deterministic Watch + Battery Saver diagnostic for the TriVox A/B/C layout.
//!
//! This deliberately composes the production ferrite-core engines; it does not pretend to model
//! BK4829 register programming, RF settling, or the physical receive-path switch.

use ferrite_core::freq::mhz;
use ferrite_core::rxsleep::{Level, RxSleep};
use ferrite_core::watch::{self, Hop, Watch};

#[derive(Debug, Default)]
struct Trace {
    saw_a_awake: bool,
    saw_b_awake: bool,
    saw_c_awake: bool,
    asleep_ticks: u32,
    awake_ticks: u32,
    activity_wakes: u32,
    slots_while_asleep: u8,
}

fn run(level: Level, activity_at_ms: Option<u32>) -> Trace {
    const WATCH: u8 = 0b111;
    const KEEP_C: u8 = 0b100;

    let freq = [mhz(438) + 60_000, mhz(439), mhz(144) + 80_000];
    let mut saver = RxSleep::new(level, 0);
    let mut watcher = Watch::new();
    let mut hop = Hop::new();
    let mut path = None;
    let mut awake = [false; 2];
    let mut trace = Trace::default();

    // Ten-millisecond steps are fine-grained relative to every production Watch/RxSleep interval.
    for now in (0..40_000u32).step_by(10) {
        if activity_at_ms == Some(now)
            && saver.activity(now as u64) == ferrite_core::rxsleep::Action::Wake
        {
            trace.activity_wakes += 1;
        }

        let _ = saver.tick(now as u64, false);
        let kept = KEEP_C & (WATCH | 1);
        // Same mask used by firmware: while asleep, all slots except the kept APRS slot are off.
        let asleep_mask = if saver.asleep() { !kept } else { 0 };
        let cfg = watch::Cfg {
            set: WATCH,
            active: 0,
            freq,
            off: asleep_mask,
            prio: KEEP_C,
            aprs: KEEP_C,
            first: true,
            ..Default::default()
        };

        // A chip reports squelch only while it had the receive path on the previous turn.
        let listened = [path == Some(0) && awake[0], path == Some(1) && awake[1]];
        let out = watcher.turn(now, &cfg, [false; 2], listened, false);
        path = hop.next(now, &out, 0);
        awake = watch::awake(&out, path, kept);

        if saver.asleep() {
            trace.asleep_ticks += 1;
            for slot in out.chip.into_iter().flatten() {
                trace.slots_while_asleep |= 1 << slot;
            }
        } else {
            trace.awake_ticks += 1;
            trace.saw_a_awake |= out.chip.contains(&Some(0));
            trace.saw_b_awake |= out.chip.contains(&Some(1));
            trace.saw_c_awake |= out.chip.contains(&Some(2));
        }
    }

    trace
}

#[test]
fn battery_save_keeps_only_aprs_c_during_sleep_and_restores_watch_a_b() {
    for level in [Level::L1, Level::L2, Level::L3] {
        let t = run(level, None);
        assert!(t.asleep_ticks > 0, "{level:?}: saver never slept: {t:?}");
        assert_eq!(t.slots_while_asleep & 0b011, 0, "{level:?}: A/B appeared while saver slept: {t:?}");
        assert_ne!(t.slots_while_asleep & 0b100, 0, "{level:?}: kept APRS C was not watched: {t:?}");
        assert!(t.saw_a_awake, "{level:?}: A was never scheduled while awake: {t:?}");
        assert!(t.saw_b_awake, "{level:?}: B was never scheduled while awake: {t:?}");
        assert!(t.saw_c_awake, "{level:?}: C was never scheduled while awake: {t:?}");
    }
}

#[test]
fn any_activity_restarts_the_production_ten_second_hold() {
    for level in [Level::L1, Level::L2, Level::L3] {
        let mut saver = RxSleep::new(level, 0);

        // Skip the production 10 s hold and 30 min recent-activity window using the
        // state machine's own deadlines; do not assume that 20 s is a sleep boundary.
        let mut now = 10_000 + 30 * 60_000 + 1;
        while !saver.asleep() {
            let deadline = saver.deadline().expect("enabled saver has a deadline");
            assert!(deadline <= now, "{level:?}: deadline {deadline} is after {now}");
            let _ = saver.tick(deadline, false);
        }

        assert_eq!(saver.activity(now), ferrite_core::rxsleep::Action::Wake,
            "{level:?}: activity must wake a sleeping receiver");
        assert!(!saver.asleep(), "{level:?}: activity left receiver asleep");
        assert_eq!(saver.deadline(), Some(now + ferrite_core::rxsleep::HOLD_MS),
            "{level:?}: activity did not restart the production 10 s hold");

        let _ = saver.tick(now + ferrite_core::rxsleep::HOLD_MS - 1, false);
        assert!(!saver.asleep(), "{level:?}: receiver slept before the hold expired");
        let _ = saver.tick(now + ferrite_core::rxsleep::HOLD_MS, false);
        assert!(saver.asleep(), "{level:?}: receiver did not resume cycling after hold");
    }
}

#[test]
fn battery_save_off_never_enters_sleep() {
    let t = run(Level::Off, None);
    assert_eq!(t.asleep_ticks, 0, "OFF unexpectedly slept: {t:?}");
    assert!(t.saw_a_awake && t.saw_b_awake && t.saw_c_awake, "OFF did not schedule all three slots: {t:?}");
}
