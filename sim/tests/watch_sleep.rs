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

#[derive(Debug, Default)]
struct LayoutTrace {
    awake_by_chip: [u8; 2],
    asleep_by_chip: [u8; 2],
}

fn run_layout(level: Level, freq: [ferrite_core::freq::Freq10; 3]) -> LayoutTrace {
    const WATCH: u8 = 0b111;
    const KEEP_C: u8 = 0b100;

    let mut saver = RxSleep::new(level, 0);
    let mut watcher = Watch::new();
    let mut hop = Hop::new();
    let (mut path, mut awake) = (None, [false; 2]);
    let mut trace = LayoutTrace::default();

    for now in (0..40_000u32).step_by(10) {
        let _ = saver.tick(now as u64, false);
        let kept = KEEP_C & (WATCH | 1);
        let off = if saver.asleep() { !kept } else { 0 };
        let cfg = watch::Cfg {
            set: WATCH,
            active: 0,
            freq,
            off,
            prio: KEEP_C,
            aprs: KEEP_C,
            first: true,
            ..Default::default()
        };
        let listened = [path == Some(0) && awake[0], path == Some(1) && awake[1]];
        let out = watcher.turn(now, &cfg, [false; 2], listened, false);
        path = hop.next(now, &out, 0);
        awake = watch::awake(&out, path, kept);

        for (chip, slot) in out.chip.into_iter().enumerate() {
            if let Some(slot) = slot {
                if saver.asleep() {
                    trace.asleep_by_chip[chip] |= 1 << slot;
                } else {
                    trace.awake_by_chip[chip] |= 1 << slot;
                }
            }
        }
    }
    trace
}

/// The user's A/B band comparison, with APRS C kept on 144.800 MHz:
/// UHF A/B occupy chip 1 while C occupies chip 0; VHF A/B and C all share chip 0.
/// This checks the production Watch/RxSleep scheduler only, not RF reception.
#[test]
fn uhf_and_vhf_same_chip_layouts_restore_the_expected_slots_after_battery_save() {
    use ferrite_core::freq::band;

    let uhf = [mhz(438) + 60_000, mhz(439), mhz(144) + 80_000];
    let vhf = [mhz(144) + 10_000, mhz(144) + 20_000, mhz(144) + 80_000];

    assert_eq!([band(uhf[0]).1, band(uhf[1]).1, band(uhf[2]).1], [1, 1, 0]);
    assert_eq!([band(vhf[0]).1, band(vhf[1]).1, band(vhf[2]).1], [0, 0, 0]);

    for level in [Level::L1, Level::L2, Level::L3] {
        let u = run_layout(level, uhf);
        assert_eq!(u.asleep_by_chip, [0b100, 0], "{level:?}: UHF layout must keep only C on chip 0 during sleep: {u:?}");
        assert_eq!(u.awake_by_chip, [0b100, 0b011], "{level:?}: UHF A/B must return to chip 1 beside C on chip 0: {u:?}");

        let v = run_layout(level, vhf);
        assert_eq!(v.asleep_by_chip, [0b100, 0], "{level:?}: VHF layout must keep only C on chip 0 during sleep: {v:?}");
        assert_eq!(v.awake_by_chip, [0b111, 0], "{level:?}: VHF A/B/C must all return to chip 0: {v:?}");
    }
}

