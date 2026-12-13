//! The channel browser (C8-C10): the views' help in the picker, Recent, Nearby without positions, and the
//! actions' renumber, move and BACK.

use super::*;
use crate::chan::{channel, ChanWrite, ChannelStore, NO_ZONE};
use crate::screens::browse::{Browse, Mode, PICKER};

fn br(t: &T) -> Browse {
    match t.screen() {
        Screen::Browse(b) => b,
        s => panic!("not the browser: {}", s.name()),
    }
}

/// The picker on the view `name` (after the zones).
fn view(t: &mut T, k: u16) {
    t.open(Dest::Browse);
    let z = t.s.zones();
    t.app.screen = Screen::Browse(Browse { view: PICKER, cur: crate::screens::lists::Cursor { sel: z + k, top: z + k - 8.min(z + k) }, ..Browse::new() });
    t.draw();
}

fn open_hf_edit(t: &mut T, num: u16) {
    let mut ch = channel(num, NO_ZONE, ferrite_core::freq::mhz(7) + 74_000, "HF memory", crate::slot::DEFAULT_CFG);
    ch.cfg.mode = crate::screens::hf::AM;
    t.s.apply(ChanWrite::Put { ch, from: None });
    t.open(Dest::Browse);
    let pos = (0..t.s.count()).find(|&i| t.s.by_number(i).is_some_and(|c| c.num == num)).unwrap();
    t.app.screen = Screen::Browse(Browse { view: 1, cur: crate::screens::lists::Cursor { sel: pos, top: 0 }, mode: Mode::Actions(0), ..Browse::new() });
    t.tap(Key::Menu);
}

/// CHAN-14, CHAN-25, CHAN-29: the picker's help names each view.
#[test]
fn picker_help() {
    let mut t = T::new();
    view(&mut t, 0);
    t.shows("Every channel, zoned or not");
    view(&mut t, 1);
    t.shows("Every channel on this band");
    view(&mut t, 6);
    t.shows("Channels heard lately, from the event log");
}

/// CHAN-25: Recent is empty until a channel is used, then lists it, newest first.
#[test]
fn recent_view() {
    let mut t = T::new();
    view(&mut t, 6);
    t.tap(Key::Menu);
    t.shows("Nothing recent");
    let c = t.s.zone_at(0, 1).unwrap();
    t.s.used(c.num);
    t.draw();
    t.shows("newest first");
    t.shows(&String::from_utf8_lossy(c.name()));
}

/// CHAN-29: Nearby with a fix but no channel with a position says how they are set (the terminal, the link: LINK-53).
#[test]
fn nearby_without_positions() {
    let mut t = T::new();
    t.s.hide_positions(true);
    view(&mut t, 7);
    t.tap(Key::Menu);
    t.shows("No channels with a position");
}

/// C10: renumber to a free number (said in a toast), a move to the zone it is in changes nothing; BACK from the
/// actions returns to the list.
#[test]
fn renumber_and_move() {
    let mut t = T::new();
    t.open(Dest::Browse);
    t.tap(Key::Menu); // the first zone
    t.tap(Key::Menu); // the first channel's actions
    assert!(matches!(br(&t).mode, Mode::Actions(0)));
    t.tap(Key::Exit);
    assert_eq!(br(&t).mode, Mode::List);
    let c = t.s.zone_at(0, 0).unwrap();
    t.tap(Key::Menu);
    t.knob(3); // Renumber
    t.tap(Key::Menu);
    assert_eq!(br(&t).mode, Mode::Renumber);
    let free = (c.num + 1..1000).find(|&n| t.s.by_num(n).is_none()).unwrap();
    for _ in c.num..free {
        t.knob(1);
    }
    t.tap(Key::Menu);
    assert_eq!(t.toast(), std::format!("{} / CH {:03}", String::from_utf8_lossy(c.name()), free + 1));
    assert!(t.s.by_num(free).is_some(), "renumbered");
    // Move to the zone it is in: nothing changes
    t.tap(Key::Menu);
    t.knob(2); // Move
    t.tap(Key::Menu);
    t.app.toast = None;
    let z = t.s.by_num(free).unwrap().0.zone;
    t.app.screen = Screen::Browse(Browse { mode: Mode::Move, cur: crate::screens::lists::Cursor { top: z, ..br(&t).cur }, ..br(&t) });
    t.tap(Key::Menu);
    assert_eq!(t.toast(), "", "the same zone: no move");
    assert_eq!(br(&t).mode, Mode::List);
}

/// C10: Edit on an HF-only record opens a stable direct editor without loading it into a slot or changing HF mode.
#[test]
fn hf_edit_opens_directly_and_disables_undo_safely() {
    use crate::slot::Item;
    let mut t = T::ready();
    let num = 3705;
    let hf = (ferrite_core::freq::mhz(5) + 25_000, crate::screens::hf::USB);
    (t.app.set.hf.freq, t.app.set.hf.mode) = hf;
    t.app.change(Item::Squelch, 1);
    assert!(t.app.undo.is_some());
    let active = t.app.active as usize;
    let slot_vfo = t.app.slots[active].vfo;
    let slot_ch = t.app.slots[active].ch;
    let slot_cfg = t.app.slots[active].cfg;
    let _ = t.cmds();

    open_hf_edit(&mut t, num);
    assert!(matches!(t.screen(), Screen::ChEdit(c) if c.stored_num() == Some(num)));
    assert_eq!((t.app.set.hf.freq, t.app.set.hf.mode), hf);
    assert_eq!((t.app.slots[active].vfo, t.app.slots[active].ch, t.app.slots[active].cfg), (slot_vfo, slot_ch, slot_cfg));
    assert!(!t.ui().contains("\"Undo\""), "direct editor never hints Undo");
    t.tap(Key::Star);
    assert!(t.app.undo.is_some(), "* did not consume the unrelated slot Undo");
    let cmds = t.cmds();
    assert!(!cmds.iter().any(|c| matches!(c, RadioCmd::TuneSlot { .. } | RadioCmd::SlotParam { .. } | RadioCmd::Active(_) | RadioCmd::Hf { .. })), "{cmds:?}");
    t.tap(Key::Exit);
    assert!(matches!(t.screen(), Screen::Browse(b) if b.mode == Mode::Actions(0)), "BACK returns to the channel actions");
}

/// A target deleted while editing backs out through the editor without changing a different channel.
#[test]
fn deleted_hf_target_backs_out_without_editing_another_record() {
    let mut t = T::new();
    let num = 3706;
    open_hf_edit(&mut t, num);
    let other = t.s.by_number(0).expect("sample channel");
    t.s.apply(ChanWrite::Delete(num));
    t.tap(Key::Down);
    assert!(matches!(t.screen(), Screen::Browse(b) if b.mode == Mode::Actions(0)));
    assert_eq!(t.s.get(other.num), Some(other), "no replacement target was edited");
    assert_eq!(t.app.pop_write(), None, "no channel write for the deleted target");
}

/// Direct editing while HF mode is running leaves the SI4732 and every active slot untouched.
#[test]
fn stored_hf_edit_preserves_an_active_hf_mode() {
    let mut t = T::ready();
    t.open(Dest::HfMode);
    assert!(matches!(t.screen(), Screen::Hf(_)), "starts on the actual HF screen");
    assert_eq!(t.app.radio.mode, crate::screens::activity::Mode::Hf);
    let hf = (t.app.set.hf.freq, t.app.set.hf.mode);
    let active = t.app.active;
    let slots = t.app.slots.iter().map(|s| (s.vfo_mode, s.vfo, s.cfg, s.mem, s.zone, s.pos, s.ch, s.clar)).collect::<std::vec::Vec<_>>();
    let _ = t.cmds(); // Discard the HF-mode start command before measuring the edit path.

    let num = 3707;
    open_hf_edit(&mut t, num);
    assert_eq!(t.app.radio.mode, crate::screens::activity::Mode::Hf, "HF mode remains active below Browse and the editor");
    let mut cmds = t.cmds(); // Include Browse and direct-editor opening, not only the field write.
    t.taps(&[Key::Down, Key::Down, Key::Down, Key::Down, Key::Down, Key::Right, Key::Right]); // APRS flag
    cmds.extend(t.cmds());
    t.knob(1);
    cmds.extend(t.cmds());

    assert_ne!(t.s.get(num).unwrap().flags & crate::chan::FLAG_APRS, 0, "stored channel field was saved");
    assert_eq!((t.app.set.hf.freq, t.app.set.hf.mode), hf, "HF VFO frequency and mode are unchanged");
    assert_eq!(t.app.radio.mode, crate::screens::activity::Mode::Hf, "HF mode was neither stopped nor restarted");
    assert_eq!(t.app.active, active);
    assert_eq!(
        t.app.slots.iter().map(|s| (s.vfo_mode, s.vfo, s.cfg, s.mem, s.zone, s.pos, s.ch, s.clar)).collect::<std::vec::Vec<_>>(),
        slots,
        "no active slot state changed"
    );
    assert!(!cmds.iter().any(|c| matches!(c, RadioCmd::Hf { .. } | RadioCmd::TuneSlot { .. } | RadioCmd::SlotParam { .. } | RadioCmd::Active(_))), "no HF or slot retune/update commands: {cmds:?}");
}

/// Confirming a stored frequency after its target is deleted backs safely to Browse without changing another record.
#[test]
fn deleted_hf_target_while_frequency_entry_is_open_is_safe() {
    use crate::screens::entry::{Entry, EntryFor};
    let mut t = T::ready();
    t.open(Dest::HfMode);
    assert_eq!(t.app.radio.mode, crate::screens::activity::Mode::Hf);
    let hf = (t.app.set.hf.freq, t.app.set.hf.mode);
    let _ = t.cmds(); // Discard HF-mode start and the harness's initial slot commands.

    let num = 3708;
    open_hf_edit(&mut t, num);
    let count = t.s.count();
    let other_channels = (0..count).filter_map(|i| t.s.by_number(i)).filter(|ch| ch.num != num).collect::<std::vec::Vec<_>>();
    let mut cmds = t.cmds(); // Include Browse and direct-editor opening after the HF start was drained.
    t.app.screen = Screen::ChEdit(crate::screens::chedit::ChEdit::stored(2, num).unwrap());
    t.tap(Key::Menu);
    let Screen::Entry(mut entry) = t.screen() else { panic!("FREQ did not open Entry") };
    cmds.extend(t.cmds());
    assert_eq!(entry.stored_channel.map(|n| n.get() - 1), Some(num));
    let typed = Entry::with_freq(EntryFor::ChannelFreq, ferrite_core::freq::mhz(7) + 125_000);
    (entry.buf, entry.n, entry.wide) = (typed.buf, typed.n, typed.wide);
    t.app.screen = Screen::Entry(entry);
    assert_eq!(t.app.pop_write(), None, "no pending channel write before deletion");

    t.s.apply(ChanWrite::Delete(num)); // The Entry target disappears while the screen is open.
    t.tap(Key::Menu); // Confirm the typed frequency against the now-missing stable target.
    cmds.extend(t.cmds());

    assert!(matches!(t.screen(), Screen::Browse(b) if b.mode == Mode::Actions(0)), "missing target returns safely to Browse");
    assert_eq!(t.s.count(), count - 1, "confirmation did not create a replacement channel");
    assert_eq!(t.s.get(num), None);
    let after = (0..t.s.count()).filter_map(|i| t.s.by_number(i)).collect::<std::vec::Vec<_>>();
    assert_eq!(after, other_channels, "no unrelated stored channel changed");
    assert_eq!(t.app.pop_write(), None, "missing-target confirmation queued no write");
    assert_eq!((t.app.set.hf.freq, t.app.set.hf.mode), hf);
    assert_eq!(t.app.radio.mode, crate::screens::activity::Mode::Hf);
    assert!(!cmds.iter().any(|c| matches!(c, RadioCmd::Hf { .. } | RadioCmd::TuneSlot { .. } | RadioCmd::SlotParam { .. } | RadioCmd::Active(_))), "missing-target confirmation emitted no retune/update commands: {cmds:?}");
}
