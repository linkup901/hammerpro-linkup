use super::*;
use crate::io::timeline::tests::{options, play, state, waits};

/// Made up: the scene of `waits` in the game, after another start of the same script, with broken lines and other text.
const LOG: &str = "\
] developer 2
(12.00) input <NULL>: first.BeginSequence()
(13.50) input first: relay.Trigger()
Host_WriteConfiguration: Wrote cfg/config.cfg
(75.25) input <NULL>: first.BeginSequence()
scripted_sequence 1105:\"first\" using NPC 590:\"leader\"(leader)
(75.30) input : test_camera.Enable()
(75.40) input train: relay.InPass()
(77.0
(77.00) output: (scripted_sequence,first) -> (relay,Trigger)()
(77.00) input first: relay.Trigger()
(77.00) output: (logic_relay,relay) -> (second,BeginSequence,3.0)()
setpos 1 2 3(78.02) input relay: beep.PlaySound()
(80.02) input <NULL>: second.BeginSequence()
(8x.02) input <NULL>: second.BeginSequence()
(82.10) output: (scripted_sequence,second) -> (clock,Enable)()
(82.10) input second: clock.Enable()
(83.00) input relay: beep.PlaySound()
(95.00) input <NULL>: first.Kill()
";

fn compared(log: &GameLog, start: usize) -> (Timeline, Comparison) {
    let mut s = state(waits());
    let t = play(&mut s, &options("first", "BeginSequence", 15.0));
    let c = compare(&s, &t, log, start);
    (t, c)
}

fn row<'a>(c: &'a Comparison, name: &str, input: &str) -> Vec<&'a Row> {
    c.rows.iter().filter(|r| r.name == name && r.input == input).collect()
}

#[test]
fn a_log_with_broken_lines_is_paired_with_the_preview() {
    let log = GameLog::parse(LOG.as_bytes());
    assert_eq!(log.lines.len(), 14, "{:#?}", log.lines);
    let (t, c) = compared(&log, 1);
    assert_eq!((c.starts.as_slice(), c.start, c.unknown), ([12.0, 75.25].as_slice(), 1, 1));
    assert!((c.until - 15.0).abs() < 0.01, "{}", c.until);
    let start = row(&c, "first", "BeginSequence");
    assert_eq!((start.len(), start[0].game, start[0].preview), (1, Some(0.0), Some(0.0)));
    let second = row(&c, "second", "BeginSequence")[0];
    assert!((second.game.expect("in the log") - 4.77).abs() < 1e-6, "{second:?}");
    let actor = t.lanes.iter().position(|l| l.kind == LaneKind::Actor).expect("the leader");
    let relay = t.lanes.iter().position(|l| l.entity == Some(6)).expect("the relay");
    assert_eq!(second.lanes, [actor, relay]);
    let ends: Vec<&Row> = c.rows.iter().filter(|r| r.kind == RowKind::Script).collect();
    assert!(ends.len() == 2 && ends.iter().all(|r| r.difference().is_some()), "{ends:#?}");
    // The second beep only the game had; the engine's own input and the unknown camera are not listed.
    let beeps = row(&c, "beep", "PlaySound");
    assert_eq!(beeps.iter().map(|b| b.preview.is_some()).collect::<Vec<_>>(), [true, false], "{beeps:#?}");
    assert_eq!(c.alone().0, 1, "{:#?}", c.rows);
    assert!(row(&c, "third", "BeginSequence").iter().all(|r| r.game.is_none() && r.preview.is_some()));
    assert!(row(&c, "relay", "InPass").is_empty() && row(&c, "first", "Kill").is_empty());
    let sizes: Vec<f64> = c.rows.iter().filter_map(Row::difference).map(f64::abs).collect();
    assert!(sizes.is_sorted_by(|a, b| a >= b), "{sizes:?}");
    assert_eq!(c.sums().1, sizes[0]);
}

#[test]
fn the_first_start_ends_where_the_log_goes_on_with_another() {
    let (_, c) = compared(&GameLog::parse(LOG.as_bytes()), 0);
    assert_eq!(row(&c, "relay", "Trigger")[0].game, Some(1.5));
    let (_, c) = compared(&GameLog::parse(b"nothing\n(1.0) input a: b.C()"), 0);
    assert!(c.starts.is_empty() && c.rows.is_empty());
    // The log ends just before the preview does the last thing it has: still a pair.
    let short = "(5.00) input <NULL>: relay.Trigger()\n(7.90) input relay: second.BeginSequence()\n";
    let mut s = state(waits());
    let t = play(&mut s, &options("relay", "Trigger", 15.0));
    let c = compare(&s, &t, &GameLog::parse(short.as_bytes()), 0);
    let second = row(&c, "second", "BeginSequence");
    assert!(second.len() == 1 && second[0].difference().is_some_and(|d| d > 0.0), "{c:#?}");
    assert!(c.rows.iter().all(|r| r.at() <= c.until + 0.2), "{c:#?}");
    // Another map: the time starts again.
    let two = format!("{LOG}(1.00) input <NULL>: relay.Trigger()\n");
    let (_, c) = compared(&GameLog::parse(two.as_bytes()), 1);
    assert_eq!(row(&c, "relay", "Trigger").len(), 1);
}

#[test]
fn any_encoding_and_the_end_of_a_big_file() {
    let plain = GameLog::parse(LOG.as_bytes());
    let mut wide = vec![0xFF, 0xFE];
    wide.extend(LOG.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(GameLog::parse(&wide), plain);
    let big: Vec<u8> = LOG.encode_utf16().flat_map(u16::to_be_bytes).collect();
    assert_eq!(GameLog::parse(&big), plain);
    let latin = GameLog::parse(b"\xE9t\xE9\r\n(2.50) input : port\xE9.Open(1)\r\n");
    assert_eq!(latin.lines[0].said, Said::Input { caller: String::new(), target: "port\u{e9}".into(), input: "Open".into() });
    let dir = std::env::temp_dir().join(format!("hp_gamelog_{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let path = dir.join("console.log");
    std::fs::write(&path, LOG).expect("write");
    assert_eq!(GameLog::read(&path).expect("reads"), plain);
    let end = GameLog::read_tail(&path, 200).expect("reads");
    assert!(end.cut && !end.lines.is_empty() && plain.lines.ends_with(&end.lines), "{end:#?}");
    assert!(GameLog::read(&dir.join("no.log")).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pairs_keep_the_order_and_leave_out_what_does_not_fit() {
    assert_eq!(pair(&[1.0, 5.0], &[1.1, 3.0, 5.2]), [(0, 0), (1, 2)]);
    assert_eq!(pair(&[1.0, 3.0, 5.0], &[3.1]), [(1, 0)]);
    assert_eq!(pair(&[1.0, 9.0], &[2.0, 3.0]), [(0, 0), (1, 1)]);
    assert!(pair(&[], &[1.0]).is_empty());
}
