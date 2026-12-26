use super::*;

fn terminal(vt: &VirtualTerminal) -> &Terminal {
    &vt.screen.as_ref().expect("supported").terminal
}

fn replay(vt: &VirtualTerminal) -> VirtualTerminal {
    let (cols, rows) = vt.size();
    let mut copy = VirtualTerminal::new(cols, rows, 1 << 20);
    copy.feed(&vt.snapshot().expect("snapshot"), 0);
    copy
}

fn compare(a: &VirtualTerminal, b: &VirtualTerminal) {
    let (a, b) = (terminal(a), terminal(b));
    assert_eq!(a.active_screen_kind(), b.active_screen_kind());
    assert_eq!(a.size(), b.size());
    assert_eq!(a.cursor(), b.cursor());
    assert_eq!(a.screen().text(), b.screen().text());
    for (row, copy) in a.screen().visible_rows().zip(b.screen().visible_rows()) {
        assert_eq!(row.cells(), copy.cells());
    }
}

#[test]
fn background_updates_and_resize_restore_both_screens_and_saved_cursors() {
    let mut source = VirtualTerminal::new(32, 6, 1 << 20);
    source.feed(
        b"\x1b[>1u$ command\r\n\x1b[32m$ \x1b[?1049h\x1b[>5u\x1b[?2004h",
        0,
    );
    source.feed(b"\x1b[?25l\x1b[Hworking\x1b[5;1Hstatus", 0);
    source.resize(22, 4);
    source.feed(
        b"\x1b[H\x1b[2J\x1b[1;38;2;48;55;98mresult\x1b7\x1b[4;1Hdone",
        0,
    );
    let snapshot = String::from_utf8(source.snapshot().expect("snapshot")).expect("utf8");
    for expected in [
        "$ command",
        "result",
        "done",
        "\x1b[>1u",
        "\x1b[>5u",
        "\x1b[?2004h",
    ] {
        assert!(snapshot.contains(expected), "{snapshot:?}");
    }
    assert!(!snapshot.contains("working"));
    let mut copy = replay(&source);
    compare(&source, &copy);
    for live in [&b"\x1b8!"[..], b"\x1b[?1049l\x1b[?25lnext"] {
        source.feed(live, 0);
        copy.feed(live, 0);
        compare(&source, &copy);
    }
    assert!(terminal(&copy).screen().text().join("").contains("$ next"));
}

#[test]
fn a_snapshot_at_any_utf8_or_csi_boundary_continues_with_live_bytes() {
    let stream = "Grüße 界 🚀\x1b[2;5H\x1b[1;34mB\x1b[?25l".as_bytes();
    let mut expected = VirtualTerminal::new(28, 4, 0);
    expected.feed(stream, 0);
    for split in 0..=stream.len() {
        let mut source = VirtualTerminal::new(28, 4, 0);
        source.feed(&stream[..split], 0);
        let mut copy = replay(&source);
        source.feed(&stream[split..], 0);
        copy.feed(&stream[split..], 0);
        compare(&expected, &source);
        compare(&expected, &copy);
    }
}

#[test]
fn pending_wrap_and_sgr_survive_at_the_right_edge() {
    for line in ["abcd", "ab界", "abc☁\u{fe0f}"] {
        let mut vt = VirtualTerminal::new(4, 3, 0);
        vt.feed(format!("\x1b[38;5;172m{line}\x1b[m").as_bytes(), 0);
        let mut copy = replay(&vt);
        vt.feed(b"!", 0);
        copy.feed(b"!", 0);
        compare(&vt, &copy);
        assert_eq!(terminal(&copy).cursor().row, 1);
    }
}

#[test]
fn emoji_prompt_allows_restoring_an_active_alternate_screen() {
    let mut source = VirtualTerminal::new(30, 5, 2000);
    source.feed("☁".as_bytes(), 0);
    source.feed("\u{fe0f} command".as_bytes(), 0);
    assert_eq!(terminal(&source).cursor().col, 9);
    source.feed(b"\r\n\x1b[?1049h\x1b[Hrunning", 0);
    let mut copy = replay(&source);
    compare(&source, &copy);
    for vt in [&mut source, &mut copy] {
        vt.feed(b"\x1b[?1049l!", 0);
    }
    compare(&source, &copy);
    assert!(terminal(&copy)
        .screen()
        .text()
        .join("")
        .contains("☁ command"));
}

#[test]
fn history_is_bounded_and_primary_only() {
    let mut vt = VirtualTerminal::new(10, 2, 2000);
    vt.feed(b"discarded\r\none\r\n\x1b[4m2\x1b[m\r\nthree\r\nfour", 0);
    let copy = replay(&vt);
    compare(&vt, &copy);
    let screen = terminal(&copy).screen();
    assert_eq!(screen.all_rows().count(), 4);
    assert_eq!(
        screen.all_rows().next().expect("history").text().trim(),
        "one"
    );
    assert!(screen.all_rows().nth(1).expect("row").cells()[0]
        .pen()
        .is_underline());
    vt.feed(b"\x1b[?1049h\x1b[H1\r\n2\r\n3\r\n4\r\n5", 0);
    let copy = replay(&vt);
    compare(&vt, &copy);
    assert_eq!(terminal(&copy).primary_screen().all_rows().count(), 4);
    assert_eq!(terminal(&copy).screen().all_rows().count(), 2);
}

#[test]
fn history_preserves_wraps_and_erased_history_stays_erased_after_resize() {
    let mut vt = VirtualTerminal::new(4, 2, 1 << 20);
    vt.feed(b"abcdefghijklmnop", 0);
    let mut copy = replay(&vt);
    compare(&vt, &copy);
    vt.resize(8, 2);
    copy.resize(8, 2);
    compare(&vt, &copy);

    vt.feed(b"\r\n\x1b[34mkeep\r\nnext\x1b[1;5H\x1b7\x1b[H", 0);
    vt.feed(b"\x1b[3J\x1b8!", 0);
    vt.resize(10, 5);
    let screen = terminal(&vt).screen();
    assert!(!screen.text().join("").contains("abcd"));
    assert!(screen.text().join("").contains("keep!"));
    compare(&vt, &replay(&vt));
}

#[test]
fn incomplete_keeper_replay_cannot_become_authoritative() {
    let mut vt = VirtualTerminal::new(80, 24, 1024);
    vt.discontinuity();
    vt.feed(b"lost prefix\x1b[?2004h", 0);
    vt.resize(120, 40);
    assert!(vt.snapshot().is_none());
    assert_eq!(vt.legacy_modes(12), b"\x1b[?2004h");
}

#[test]
fn ignored_osc_and_overlong_csi_do_not_grow_snapshots() {
    let mut vt = VirtualTerminal::new(32, 4, 4096);
    vt.feed(b"\x1b]2;", 0);
    vt.feed(&vec![b'x'; 200_000], 0);
    assert!(vt.snapshot().is_none());
    vt.feed(b"\x1b\\\x1b[", 0);
    vt.feed(&vec![b';'; 200_000], 0);
    assert!(vt.snapshot().is_none());
    vt.feed(b"mkeep", 0);
    let snapshot = vt.snapshot().expect("terminated");
    assert!(snapshot.len() < 1024);
    assert!(String::from_utf8_lossy(&snapshot).contains("keep"));
}

#[test]
fn snapshots_skip_held_frames_and_never_reveal_concealed_text() {
    let mut vt = VirtualTerminal::new(32, 2, 4096);
    vt.feed(b"\x1b[?2026;25hpart", 0);
    assert!(vt.snapshot().is_none());
    vt.feed(b"ial\x1b[?2026l", 0);
    assert!(vt.snapshot().is_some());
    vt.feed(b"\x1b[38;5;8;48;2;8;8;8mcolor\x1b[58:5:8m", 0);
    assert!(vt.snapshot().is_some());
    vt.feed(b"\x1b[38;5;8;0", 0);
    vt.feed(b"8mhidden\x1b[28m", 0);
    assert!(vt.snapshot().is_none());
    vt.feed(b"\r\none\r\ntwo\r\nthree", 0);
    assert!(
        vt.snapshot().is_none(),
        "concealed cells also survive in history"
    );
    vt.feed(b"\x1bcnew", 0);
    let restored = vt.snapshot().unwrap();
    assert!(!String::from_utf8_lossy(&restored).contains("hidden"));
}

#[test]
fn never_replays_side_effects_or_partial_strings() {
    let mut vt = VirtualTerminal::new(30, 2, 0);
    vt.feed(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\", 0);
    vt.feed(b"abc\x07\x1b[6n\x1b[c\x1bP$qm\x1b\\\x1b]52;c;secret", 0);
    assert!(vt.snapshot().is_none());
    vt.feed(
        b"\x07\x1b]8;;https://example.org\x1b\\link\x1b]8;;\x1b\\",
        0,
    );
    let snapshot = String::from_utf8(vt.snapshot().expect("snapshot")).expect("utf8");
    assert!(snapshot.contains("abclink"));
    for forbidden in [
        "secret", "\x07", "\x1b]", "\x1bP", "\x1b[6n", "\x1b[c", "\u{90}",
    ] {
        assert!(!snapshot.contains(forbidden), "{snapshot:?}");
    }
}

#[test]
fn unsupported_content_suspends_snapshots_until_it_clears() {
    let mut vt = VirtualTerminal::new(20, 2, 0);
    vt.feed("e\u{301}".as_bytes(), 0);
    assert!(vt.snapshot().is_none());
    vt.feed(b"\x1b[2J\x1b[Hvisible", 0);
    assert!(vt.snapshot().is_some());
    vt.feed(b"\x1b[?6h", 0);
    assert!(vt.snapshot().is_none());
    vt.feed(b"\x1b[?6l", 0);
    assert!(vt.snapshot().is_some());
    for image in [&b"\x1b_Gf=24;AAAA\x1b\\"[..], b"\x1bP1;q#0\x1b\\"] {
        vt.feed(image, 0);
        assert!(vt.snapshot().is_none());
        vt.feed(b"\x1bc", 0);
        assert!(vt.snapshot().is_some());
    }
}

#[test]
fn bad_dimensions_or_excessive_work_fall_back_to_legacy_replay() {
    for (cols, rows) in [(0, 0), (u16::MAX, 1), (80, u16::MAX)] {
        let vt = VirtualTerminal::new(cols, rows, usize::MAX);
        assert!(vt.snapshot().is_none());
    }
    let mut vt = VirtualTerminal::new(500, 300, 0);
    vt.feed(b"\x1b[?2004h", 0);
    vt.feed(&b"\x1b[2J".repeat(100), 0);
    assert!(vt.snapshot().is_none());
    assert_eq!(vt.legacy_modes(10), b"\x1b[?2004h");

    let mut vt = VirtualTerminal::new(500, 48, 0);
    vt.resize(1, 24);
    assert!(vt.snapshot().is_none());
    let mut vt = VirtualTerminal::new(80, 24, 0);
    vt.feed(b"\x1b[4hX\x1b[65535b", 0);
    assert!(vt.snapshot().is_none());
}

/// A narrower client wraps every cell a snapshot paints, so a row must not be
/// filled up to the width it had.
#[test]
fn rows_are_not_padded_to_the_width_of_the_snapshot() {
    let mut source = VirtualTerminal::new(40, 8, 1 << 20);
    source.feed(
        b"\x1b[1;34mdoc\x1b[0m\r\nabc  \r\n\x1b[44m          \x1b[0m\r\n",
        0,
    );
    // Wide characters, a full row that wraps into a blank one, the bottom row.
    source.feed("\u{6f22}\u{5b57}\r\n".as_bytes(), 0);
    source.feed("x".repeat(41).as_bytes(), 0);
    source.feed(b"\x08 \r\n$ ", 0);
    let snapshot = String::from_utf8(source.snapshot().expect("snapshot")).expect("utf8");
    compare(&source, &replay(&source));
    for text in [
        "doc\x1b[0m\r\n",
        "\r\nabc\r\n",
        // The colored cells are content and stay.
        "\x1b[44m \x1b[9b\x1b[49m\r\n",
        "\r\n\u{6f22}\u{5b57}\r\n",
        // The blank row keeps the cell that commits the wrap.
        "x\x1b[39b \r\n$",
    ] {
        assert!(snapshot.contains(text), "{text:?} in {snapshot:?}");
    }
}

/// Any blank cell left at the end of a row wraps in a client one column
/// narrower than it, in the bottom row as well.
#[test]
fn short_padding_is_dropped_from_every_row() {
    for (live, rows) in [
        ("123456789\r\nB", "123456789\r\nB\r\n\x1b"),
        ("\r\n\r\n\r\n123456\x1b[2;2H", "\r\n123456\x1b"),
        ("\r\n\r\n\r\n123456789\x1b[2;2H", "\r\n123456789\x1b"),
    ] {
        let mut source = VirtualTerminal::new(10, 4, 1 << 20);
        source.feed(live.as_bytes(), 0);
        let snapshot = String::from_utf8(source.snapshot().expect("snapshot")).expect("utf8");
        assert!(snapshot.contains(rows), "{rows:?} in {snapshot:?}");
        compare(&source, &replay(&source));
    }
}

/// REP repeats the character a client printed last, which a snapshot must
/// leave as the one before the cursor and not as the end of another row.
#[test]
fn a_snapshot_ends_with_the_character_that_was_printed_last() {
    for (live, last) in [
        ("AB", "\x1b[1;2H\x1b[0mB"),
        ("A ", "\x1b[1;2H\x1b[0m "),
        ("A\x1b[1m \x1b[", "\x1b[1;2H\x1b[0;1m "),
        (
            "\x1b[4;1Hstatus\x1b[1;1H\u{6f22}",
            "\x1b[1;1H\x1b[0m\u{6f22}",
        ),
    ] {
        let mut source = VirtualTerminal::new(10, 4, 1 << 20);
        source.feed(live.as_bytes(), 0);
        let snapshot = String::from_utf8(source.snapshot().expect("snapshot")).expect("utf8");
        let (_, after) = snapshot.rsplit_once(last).expect("printed again");
        // Only the state of the pen and the modes follows.
        assert!(!after.contains('H'), "{snapshot:?}");
        compare(&source, &replay(&source));
    }
    // A moved cursor stands behind no printed character, and without autowrap
    // it stays on the one in the last column. Nothing is written.
    for (live, cursor) in [
        ("A\x1b[2;5H", "\x1b[2;5H"),
        ("\x1b[?7labcdefgh\u{6f22}", "\x1b[1;10H"),
    ] {
        let mut source = VirtualTerminal::new(10, 4, 1 << 20);
        source.feed(live.as_bytes(), 0);
        let snapshot = String::from_utf8(source.snapshot().expect("snapshot")).expect("utf8");
        assert!(snapshot.contains(cursor), "{snapshot:?}");
        compare(&source, &replay(&source));
    }
}

/// A client that attaches after a redraw gets the text where the program put it.
#[test]
fn a_row_that_comes_and_goes_leaves_the_text_in_its_place() {
    // Above the last row of the primary screen avt takes a row out of the
    // history and drops one below, whichever way the size goes.
    let alternate = [1, 6, 10].map(|cursor| ("\x1b[?1049h", cursor));
    for (start, cursor) in alternate.into_iter().chain([("", 10)]) {
        let mut source = VirtualTerminal::new(20, 10, 1 << 20);
        source.feed("earlier\r\n".repeat(30).as_bytes(), 0);
        source.feed(start.as_bytes(), 0);
        for row in 1..=10 {
            source.feed(format!("\x1b[{row};1Hrow {row}  ").as_bytes(), 0);
        }
        source.feed(format!("\x1b[{cursor};3H").as_bytes(), 0);
        let before = replay(&source);
        source.resize(20, 11);
        source.resize(20, 10);
        compare(&source, &before);
        compare(&replay(&source), &before);
    }
}
