//! Character sets: what each holds, compared with the text of the specification, which slot a
//! byte is taken from, and that all of it survives being handed over.

use ori_vt::Terminal;
use ori_vt::grid::Size;

const SIZE: Size = Size { rows: 4, columns: 100 };

fn after(bytes: impl AsRef<[u8]>) -> Terminal {
    let mut t = Terminal::new(SIZE, 10);
    t.advance(bytes.as_ref());
    t
}

fn line(t: &Terminal, row: usize) -> String {
    t.grid().row(row).text(0..usize::MAX)
}

fn shown(bytes: impl AsRef<[u8]>) -> String {
    line(&after(bytes), 0)
}

fn reply(t: &mut Terminal, bytes: &str) -> String {
    t.take_replies();
    t.advance(bytes.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

/// What a set shows at a position from 20 to 7F.
fn at(designation: &str, position: u8) -> char {
    let t = after([b"\x1b[?42h\x1b", designation.as_bytes(), b"\x0e", &[position]].concat());
    if t.cursor().column == 0 { '\0' } else { t.grid().row(0).cells()[0].ch }
}

fn row(designation: &str, from: u8, count: usize) -> String {
    (0..count).map(|n| at(designation, from + n as u8)).collect()
}

const UNUSED: char = '\u{fffd}';

#[test]
fn national_sets_are_those_of_the_specification() {
    // The table of the specification: 23 40 5B 5C 5D 5E 5F 60 7B 7C 7D 7E, `.` being ASCII.
    let places = [0x23, 0x40, 0x5b, 0x5c, 0x5d, 0x5e, 0x5f, 0x60, 0x7b, 0x7c, 0x7d, 0x7e];
    for (finals, wanted) in [
        ("B1", "............"),
        ("A", "£..........."),
        ("4", "£¾ĳ½|...¨ƒ¼´"),
        ("5C", "..ÄÖÅÜ.éäöåü"),
        ("Rf", "£à°ç§...éùè¨"),
        ("Q9", ".àâçêî.ôéùèû"),
        ("K", ".§ÄÖÜ...äöüß"),
        ("Y", "£§°çé..ùàòèì"),
        ("`E6", ".ÄÆØÅÜ.äæøåü"),
        ("Z", "£§¡Ñ¿...°ñç."),
        ("H7", ".ÉÄÖÅÜ.éäöåü"),
        ("=", "ùàéçêîèôäöüû"),
    ] {
        for end in finals.chars() {
            for (place, c) in places.into_iter().zip(wanted.chars()) {
                assert_eq!(at(&format!("){end}"), place), if c == '.' { place.into() } else { c }, "{end} {place:x}");
            }
            assert_eq!(at(&format!("){end}"), b'M'), 'M');
        }
    }
    let portuguese: String = places.into_iter().map(|p| at(")%6", p)).collect();
    assert_eq!(portuguese, "#@ÃÇÕ^_`ãçõ~");
}

#[test]
fn the_five_later_national_sets_are_those_of_the_specification() {
    assert_eq!(row(")\">", 0x61, 26), format!("ΑΒΓΔΕΖΗΘΙΚΛΜΝΧΟΠΡΣΤΥΦΞΨΩ{UNUSED}{UNUSED}"));
    assert_eq!(row(")%=", 0x60, 27), "אבגדהוזחטיךכלםמןנסעףפץצקרשת");
    assert_eq!(row(")&5", 0x60, 31), "ЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧ");
    let turkish: String = [0x26, 0x40, 0x5b, 0x5c, 0x5d, 0x5e, 0x60, 0x7b, 0x7c, 0x7d, 0x7e].map(|p| at(")%2", p)).iter().collect();
    assert_eq!(turkish, "ğİŞÖÇÜĞşöçü");
    let serbian: String = [0x40, 0x5b, 0x5c, 0x5d, 0x5e, 0x60, 0x7b, 0x7c, 0x7d, 0x7e].map(|p| at(")%3", p)).iter().collect();
    assert_eq!(serbian, "ŽŠĐĆČžšđćč");
}

#[test]
fn the_supplemental_sets_are_those_of_the_specification() {
    let supplemental = |p: u8| match p | 0x80 {
        0xa8 => '¤',
        0xd7 => 'Œ',
        0xdd => 'Ÿ',
        0xf7 => 'œ',
        0xfd => 'ÿ',
        0xa4 | 0xa6 | 0xac..=0xaf | 0xb4 | 0xb8 | 0xbe | 0xd0 | 0xde | 0xf0 | 0xfe => UNUSED,
        latin => latin.into(),
    };
    for p in 0x21..0x7f {
        assert_eq!(at(")%5", p), supplemental(p), "{p:x}");
        let turkish = [(0x28, '¨'), (0x2e, 'İ'), (0x3e, 'ı'), (0x50, 'Ğ'), (0x5e, 'Ş'), (0x70, 'ğ'), (0x7e, 'ş')];
        assert_eq!(at(")%0", p), turkish.iter().find(|t| t.0 == p).map_or(supplemental(p), |t| t.1), "{p:x}");
    }
    assert_eq!(row(")\"?", 0x40, 32), format!("ϊΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟ{UNUSED}ΠΡΣΤΥΦΧΨΩάέήί{UNUSED}ό"));
    assert_eq!(row(")\"?", 0x60, 30), format!("ϋαβγδεζηθικλμνξο{UNUSED}πρστυφχψωςύώ΄"));
    assert_eq!((at(")\"4", 0x28), at(")\"4", 0x2a), at(")\"4", 0x3a), at(")\"4", 0x50)), ('¨', '×', '÷', UNUSED));
    assert_eq!(row(")\"4", 0x60, 27), "אבגדהוזחטיךכלםמןנסעףפץצקרשת");
    assert_eq!(row(")&4", 0x40, 32), "юабцдефгхийклмнопярстужвьызшэщчъ");
    assert_eq!(row(")&4", 0x60, 31), "ЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧ");
}

#[test]
fn graphics_and_technical_signs_are_those_of_the_specification() {
    for end in ['0', '2'] {
        assert_eq!(row(&format!("){end}"), 0x5f, 32), " ◆▒␉␌␍␊°±␤␋┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·");
        assert_eq!(at(&format!("){end}"), b'A'), 'A');
    }
    let technical = [
        "\0⎷┌─⌠⌡│⎡⎣⎤⎦⎧⎩⎫⎭⎨", "⎬...........≤≠≥∫", "∴∝∞÷Δ∇ΦΓ∼≃Θ×Λ⇔⇒≡", "ΠΨ.Σ..√ΩΞΥ⊂⊃∩∪∧∨", "¬αβχδεφγηιθκλ.ν∂", "πψρστ.ƒωξυζ←↑→↓\0",
    ];
    for (n, wanted) in technical.iter().enumerate() {
        for (p, c) in (0x20 + 16 * n as u8..).zip(wanted.chars()).filter(|(_, c)| *c != '\0') {
            assert_eq!(at(")>", p), if c == '.' { UNUSED } else { c }, "{p:x}");
        }
    }
}

/// Some of each registered set, as its chart in the register shows it.
#[test]
fn registered_sets_hold_what_their_charts_show() {
    for (designation, from, wanted) in [
        (")@", 0x24, "¤%"),
        (")D", 0x5b, "ÆØ"),
        (")F", 0x5b, "ÄÖ"),
        (")G", 0x5b, "ÄÖÅ"),
        (")I", 0x21, "。「」、・ヲァ"),
        (")J", 0x5c, "¥"),
        (")L", 0x5b, "ÃÇÕ"),
        (")M", 0x22, "ƁƇƊƉ"),
        (")N", 0x40, "юабцде"),
        (")O", 0x25, "‰†@°"),
        (")P", 0x26, "†§′‘“«"),
        (")S", 0x41, "ΑΒ"),
        (")T", 0x24, "¥"),
        (")U", 0x5b, "ΩΘΦΛΣ"),
        (")V", 0x5b, "←½→↑⌗—a"),
        (")W", 0x22, "\u{fffd}\u{fffd}$%\u{fffd}"),
        (")X", 0x41, "ΑΒΓΔΕΖ"),
        (")[", 0x61, "Α"),
        (")\\", 0x61, "ΑΒΨΔΕΦΓ"),
        (")]", 0x3a, "αβγσΞ"),
        (")]", 0x6a, "⁺⁻√ΔΛΩ₀"),
        (")^", 0x30, "αβγσΣμνω"),
        (")^", 0x40, "юабцд"),
        (")_", 0x5b, "پڤگءاب"),
        (")a", 0x5b, "ÆØÅ"),
        (")b", 0x61, "Æ"),
        (")c", 0x21, "🬀🬁🬂🬃🬄"),
        (")d", 0x50, "│─┌┐└┘├┤┬┴┼→←↑↓"),
        (")e", 0x41, "⍺⊥∩⌊∊_∇∆⍳∘'⎕"),
        (")g", 0x5b, "ÃÇÕ"),
        (")g", 0x7e, "~"),
        (")h", 0x5b, "¡ÑÇ¿"),
        (")i", 0x5b, "ÉÖÜ"),
        (")j", 0x41, "ΑΒΓ"),
        (")k", 0x41, "ءآأؤإئاب"),
        (")l", 0x61, "Æ"),
        (")m", 0x5b, "\u{fffd}¥⑂\u{fffd}\u{fffd}"),
        (")n", 0x5b, "[¥]^_\u{fffd}a"),
        (")o", 0x23, "£"),
        (")p", 0x5b, "[¥]^_\u{fffd}"),
        (")q", 0x25, "\\\u{fffd}"),
        (")r", 0x31, "ア"),
        (")s", 0x30, "0123456789"),
        (")t", 0x5a, "◢◣"),
        (")u", 0x41, "ABC"),
        (")v", 0x61, "Æ"),
        (")w", 0x5b, "âçêî"),
        (")x", 0x5b, "âçêÉ"),
        (")y", 0x30, "▄▗"),
        (")z", 0x5b, "ŠĐĆČ"),
        ("){", 0x5b, "ШЂЋЧ"),
        (")|", 0x61, "Æ"),
        (")}", 0x5b, "ШЃЌЧ"),
        (")!@", 0x41, "ΑΒ"),
        (")!A", 0x5b, "¡Ñ]¿"),
        (")!B", 0x22, "\"\u{fffd}\u{fffd}%"),
        (")!C", 0x5b, "ÉÍÚÁ"),
        (")!D", 0x41, "ABÇDEÄFGHIJŽ"),
        (")!E", 0x21, "ŁØĐÞÆŒ"),
        (")!F", 0x31, "ABÇDEÄ"),
        ("-@", 0x40, "юабцдефг"),
        ("-A", 0x40, "ÀÁÂÃÄÅÆÇ"),
        ("-B", 0x21, "Ą˘Ł¤ĽŚ"),
        ("-C", 0x21, "Ħ˘£¤\u{fffd}Ĥ"),
        ("-D", 0x21, "ĄĸŖ¤ĨĻ"),
        ("-E", 0x7b, "┤┬┼¬█"),
        ("-F", 0x41, "ΑΒΓΔ"),
        ("-F", 0x24, "\u{fffd}\u{fffd}¦"),
        ("-G", 0x41, "ءآأؤ"),
        ("-H", 0x60, "אבגד"),
        ("-I", 0x24, "$ĽŚ"),
        ("-J", 0x24, "$¥\u{fffd}§"),
        ("-K", 0x22, "∧∨∩∪⊂⊃"),
        ("-K", 0x39, "≤≠≥⇔¬∀∃"),
        ("-L", 0x21, "ЁЂЃЄ"),
        ("-M", 0x50, "Ğ"),
        ("-M", 0x6a, "ê"),
        ("-N", 0x5c, "⅛⅜⅝⅞\u{2126}"),
        ("-O", 0x30, "АБВГ"),
        ("-P", 0x41, "ĞĠĢĤĦĨİ"),
        ("-Q", 0x40, "┃━┏┓┗┛"),
        ("-R", 0x50, "—¹®©™♪"),
        ("-S", 0x60, "אבגד"),
        ("-T", 0x21, "กขฃ"),
        ("-U", 0x28, "ÈÉÊË،"),
        ("-V", 0x21, "ĄĒĢĪĨĶ"),
        ("-X", 0x4c, "ǪǬƷǮ"),
        ("-Y", 0x21, "”¢£¤„"),
        ("-Z", 0x21, "ĂÂÊÔƠƯĐ"),
        ("-[", 0x21, "⌝⎍⎎◇⎏⎐⎑⎒©"),
        ("-\\", 0x28, "Ẁ©Ẃ«Ỳ"),
        ("-]", 0x21, "ČčĐđǤǥ§Ǧ"),
        ("-^", 0x60, "אבגד"),
        ("-_", 0x21, "Ḃḃ£ĊċḊ"),
        ("-`", 0x21, "ЁӇӒӬѢІ"),
        ("-a", 0x21, "ЁӐӒӖҪІ"),
        ("-b", 0x24, "€¥Š"),
        ("-c", 0x24, "€¥¦"),
        ("-d", 0x24, "€ĨĻ"),
        ("-e", 0x24, "€„¦"),
        ("-f", 0x24, "€„Š"),
        ("-g", 0x61, "ᚁᚂᚃᚄ"),
        ("-h", 0x2b, "Ȟ"),
        ("-i", 0x24, "€₯¦"),
        ("-j", 0x59, "€₪"),
        ("-}", 0x21, "🬀🬁🬂"),
    ] {
        assert_eq!(row(designation, from, wanted.chars().count()), wanted, "{designation}");
    }
}

#[test]
fn an_empty_set_and_unused_places_show_that_they_are() {
    assert_eq!(shown("\x1b)~\x0ea b"), format!("{UNUSED} {UNUSED}"));
    // The last place is a letter in sets of 96 only.
    assert_eq!(shown("\x1b-A\x0e\x7f\x0f\x7f\x1b)0\x0e\x7f."), "ÿ.");
}

#[test]
fn national_sets_need_their_mode_and_others_do_not() {
    assert_eq!(shown("\x1b(K[\x1b[?42h[\x1b[?42l[\x1b(A#\x1b(0q\x1b(L["), "[Ä[£─Ã");
}

#[test]
fn every_slot_is_invoked_by_its_shifts() {
    let sets = "\x1b(A\x1b)0\x1b*L\x1b+G";
    assert_eq!(shown(format!("{sets}#\x0eq\x1bn[\x1bo[\x0f#")), "£─ÃÄ£");
    // For one character, whatever comes between.
    assert_eq!(shown(format!("{sets}\x1bN[[\x1bO\x1b[1m[[")), "Ã[Ä[");
    // A longer shift takes it back.
    assert_eq!(shown(format!("{sets}\x1bN\x0f[")), "[");
    // What is UTF-8 is no byte of a set, but it is the next character.
    assert_eq!(shown(format!("{sets}\x1bNé[")), "é[");
}

#[test]
fn bytes_above_7f_are_of_the_sets_when_a_program_asks() {
    let bytes = |start: &str, rest: &[u8]| shown([start.as_bytes(), rest].concat());
    // As it is, they are UTF-8.
    assert_eq!(bytes("\x1b-L\x1b~", "Ж".as_bytes()), "Ж");
    // Nothing but Latin-1 is in the slots at first.
    assert_eq!(bytes("\x1b%@", b"a\xe9\xffz"), "aéÿz");
    assert_eq!(bytes("\x1b%@\x1b-L\x1b.F\x1b/H\x1b~", b"\xb0\x1b}\xc1\x1b|\xe0\x1bN\xc2\xe0"), "АΑאΒא");
    assert_eq!(bytes("\x1b%@\x1b-L\x1b~", b"\xb0\x1b%G\xd0\x96"), "АЖ");
    // Within a sequence, and cut anywhere.
    let mut t = after("\x1b%@");
    b"\xe9\x1b\xe9\x1b[1\xe9m\xe9".iter().for_each(|b| t.advance(&[*b]));
    assert_eq!(line(&t, 0), "ééé");
    for utf in ["\x1bc", "\x1b%G", "\x1b%/G", "\x1b%/H", "\x1b%/I"] {
        assert_eq!(bytes(&format!("\x1b%@{utf}"), "é".as_bytes()), "é", "{utf:?}");
    }
}

#[test]
fn levels_are_announced() {
    assert_eq!(shown(b"\x1b%@\x1b)L\x1b(0\x1b L[\xe9"), "[é");
    assert_eq!(shown(b"\x1b%@\x1b(0\x1b M[\xe9"), "[é");
    assert_eq!(shown(b"\x1b%@\x1b-L\x1b~\x1b(0\x1b N[\xb0"), "[А");
    for end in "ABCDEHIJKPRSTUVWZ[\\".chars() {
        assert_eq!(shown(format!("\x1b {end}a\x1b)0\x0eq")), "a─", "{end}");
    }
}

#[test]
fn accents_that_come_first_go_on_the_letter_after_them() {
    // Teletex: C2 is an acute accent, C8 a diaeresis.
    let t = after("\x1b*v\x1bNBe\x1bNH\x1bNBu.");
    assert_eq!((line(&t, 0).as_str(), t.cursor().column), ("e\u{301}u\u{308}\u{301}.", 3));
    let eight = after(b"\x1b%@\x1b)v\x1b~x\xc2e\xe1");
    assert_eq!((line(&eight, 0).as_str(), eight.cursor().column), ("xe\u{301}Æ", 3));
    // In Vietnam and in Thailand they come after it.
    assert_eq!(shown(b"\x1b%@\x1b-Z\x1b~a\xb3"), "a\u{301}");
    // Any number of them takes no more room than two.
    let many = after([b"\x1b)v\x0e".as_slice(), &[b'B'; 1000], b"\x0f\x1b[He"].concat());
    assert_eq!(line(&many, 0), "e");
}

#[test]
fn a_repeated_letter_is_the_one_that_was_seen() {
    assert_eq!(shown("\x1b(0q\x1b[3b"), "────");
    // `|` is in the Dutch set for `]`, and is something else itself.
    assert_eq!(shown("\x1b[?42h\x1b(4]\x1b[2b"), "|||");
    assert_eq!(shown("#\x1b(A\x1b[2b"), "###");
}

/// Sets of two bytes are not here: each pair takes the two columns of the one character, and
/// nothing after it is another than it was.
#[test]
fn two_byte_sets_leave_the_screen_in_order() {
    for designation in ["$@", "$A", "$B", "$(C", "$(D", "$)A", "$*B", "$+Q", "$-A", "$.F", "(!z", "(\"Z", "( @", "+#z", "&@\x1b$B"] {
        let t = after(format!("\x1b)0\x1b{designation}F|K\\\x1b(B|\r\nnext"));
        assert_eq!((line(&t, 0).trim_end_matches('z'), line(&t, 1).as_str()), ("F|K\\|", "next"), "{designation}");
    }
    // A slot that held another set holds ASCII after it.
    assert_eq!(shown("\x1b(0\x1b$Bq"), "q");
}

#[test]
fn the_preferred_set_is_chosen_and_told() {
    let mut t = after("");
    assert_eq!(reply(&mut t, "\x1b[&u"), "\x1bP0!u%5\x1b\\");
    assert_eq!(reply(&mut t, "\x1bP1!uA\x1b\\\x1b[&u"), "\x1bP1!uA\x1b\\");
    assert_eq!(reply(&mut t, "\x1bP0!u\"?\x1b\\\x1b[&u"), "\x1bP0!u\"?\x1b\\");
    // One that does not exist changes nothing.
    assert_eq!(reply(&mut t, "\x1bP0!uzzz\x1b\\\x1bP1!u\x1b\\\x1b[&u"), "\x1bP0!u\"?\x1b\\");
    t.advance(b"\x1b)<\x0eA");
    assert_eq!(line(&t, 0), "Α");
    assert_eq!(shown("\x1b)<\x0eW\x1bP1!uL\x1b\\\x1b-<0"), "ŒА");
    // The first slot has no sequence for one of 96.
    assert_eq!(shown("\x1bP1!uL\x1b\\\x1b(<0"), "0");
    for reset in ["\x1b[!p", "\x1bc"] {
        assert_eq!(reply(&mut after("\x1bP1!uA\x1b\\"), &format!("{reset}\x1b[&u")), "\x1bP0!u%5\x1b\\");
    }
}

#[test]
fn the_older_question_for_what_it_is_has_the_same_answer() {
    let mut t = after("");
    let answer = reply(&mut t, "\x1b[c");
    assert_eq!(reply(&mut t, "\x1bZ"), answer);
}

#[test]
fn sets_are_saved_with_the_cursor() {
    let sets = "\x1b(A\x1b)0\x1b*L\x1b/F\x1bn\x1b|";
    let mut t = after(format!("\x1b%@{sets}\x1bO\x1b7\x1b(B\x1b)B\x1b*B\x1b+B\x0f\x1b}}xyz\x1b8"));
    t.advance(b"A[\xc1\x0f#\x0eq");
    assert_eq!(line(&t, 0), "ΑÃΑ£─");
    // Without anything saved, they are the usual ones.
    assert_eq!(shown("\x1b(0\x1b8q"), "q");
    // One for each screen.
    assert_eq!(shown("\x1b(0\x1b7\x1b(B\x1b[?47h\x1b(A\x1b7\x1b[?47l\x1b8q"), "─");
}

#[test]
fn both_resets_bring_the_usual_letters_back() {
    for reset in ["\x1b[!p", "\x1bc"] {
        assert_eq!(shown(format!("\x1b[?42h\x1b(0\x1b)0\x1b*0\x1b+0\x0e\x1bN{reset}q\x0eq\x1bnq\x1boq\x1b(K[")), "qqqq[", "{reset:?}");
    }
}

/// Both go on alike after everything that can be in force.
#[test]
fn what_is_in_force_is_handed_over() {
    let more: Vec<u8> = [&b"q[\xe9\xb0#\x0eq[\x7f\x1bnq[\x1boq[\x1b~\xe9\xb0\x1b}\xe9\xb0\x1b|\xe9\xb0\x1b[2;1H\x1b8q[\xe9\x0eq\x1b(<W"[..]].concat();
    for sets in [
        "",
        "\x1b(0",
        "\x1b)0\x0e",
        "\x1b(A\x1b-L\x1b.F\x1b/H\x1bn\x1b|",
        "\x1b(%5\x1b)\"4\x1b*!C\x1b+&4\x1bo\x1b~",
        "\x1b[?42h\x1b(K\x1b)`\x1b*%6\x1b+%=",
        "\x1b(~\x1b-~\x1bP1!uL\x1b\\\x1b+<",
        "\x1b*0\x1bN",
        "\x1b-L\x1b/F\x1b~\x1bO",
        "\x1b*v\x1bNB\x1bNH\x1b*0",
        "\x1b-R\x1b~\x1b*0\x1bn\x1b/R\x1bOB\x1bN",
    ] {
        for coding in ["", "\x1b%@"] {
            for before in ["", "ab", "\u{4e2d}\u{6587}", "\x1b7", "x\x1b[?1049h", "\x1b[1;99Hab"] {
                for saved in ["", "\x1b7\x1b(B\x1b)B\x1b*B\x1b+B\x0f\x1b}"] {
                    let start = format!("{before}{sets}{saved}{coding}");
                    let mut old = after(&start);
                    let mut new = Terminal::new(SIZE, 10);
                    new.go_on(&old.again(10));
                    assert_eq!(new.again(10), old.again(10), "{start:?}");
                    let mut manner = after("");
                    manner.go_on(&old.manner());
                    if saved.is_empty() && !before.contains('\x1b') {
                        manner.advance(b"\x1b[3;1H");
                        let mut here = after(&start);
                        here.advance(b"\x1b[3;1H");
                        [&mut manner, &mut here].into_iter().for_each(|t| t.advance(&more[..27]));
                        assert_eq!(line(&manner, 2), line(&here, 2), "{start:?}");
                    }
                    [&mut old, &mut new].into_iter().for_each(|t| t.advance(&more));
                    for row in 0..SIZE.rows {
                        assert_eq!(line(&new, row), line(&old, row), "{start:?}");
                    }
                }
            }
        }
    }
}

/// What was printed is written down as what was seen.
#[test]
fn letters_of_any_set_are_printed_again() {
    let old = after(b"\x1b[?42h\x1b(K[]\x1b(0lqk\x1b(B\x1b*v\x1bNBe\x1b%@\x1b-L\x1b~\xb0\xb1\r\n");
    let mut new = after("");
    new.print_again(&old.written(10));
    assert_eq!((line(&new, 0), line(&old, 0).as_str()), (line(&old, 0), "ÄÜ┌─┐e\u{301}АБ"));
}

const PROMPT: &str = "\x1b]133;A\x07$ \x1b]133;B\x07";

#[test]
fn a_prompt_gets_the_usual_letters_back() {
    let strange = [
        "\x1b(0", "\x0e\x1b)0", "\x1b*0\x1bn", "\x1b+0\x1bo", "\x1b(0\x1b)0\x1b*0\x1b+0\x1bN", "\x1b*v\x1bNB", "\x1b%@\x1b-L\x1b~", "\x1b[?1049h\x1b(0\x1b%@\x1b[?47l",
    ];
    for left in strange {
        let mut t = after(format!("{PROMPT}cat it\r\n\x1b]133;C\x07{left}\r\n\x1b]133;D;0\x07\x1b[H\x1b[2J{PROMPT}"));
        t.advance("quit é \x0eq\x1bnq\x1boq\x1bNq\x1bOq".as_bytes());
        assert_eq!(line(&t, 0), "$ quit é qqqqq", "{left:?}");
    }
    // While the command runs, they are its own.
    assert_eq!(line(&after(format!("{PROMPT}\r\x1b]133;C\x07\x1b(0qq")), 0), "──");
}

/// Any output can say that a command began and ended. All it gets is ASCII.
#[test]
fn a_mark_from_a_stranger_brings_nothing_but_ascii() {
    let mut t = after("\x1b[?42h\x1b(0\x1b)A\x1b%@\x1b]133;D\x07");
    t.advance(b"q");
    assert_eq!(line(&t, 0), "─", "an end without a beginning is none");
    t.advance("\x1b]133;C\x07\x1b]133;D\x07q#é".as_bytes());
    assert_eq!(line(&t, 0), "─q#é");
}

#[test]
fn any_designation_is_harmless() {
    let ends: Vec<u8> = (0x30..0x7f).collect();
    let mut t = after("\x1b[?42h\x1b%@");
    for slot in b"()*+-./$,!\"&%# " {
        for before in ["", " ", "!", "\"", "#", "$", "%", "&", "'", "(", ")", "!!", "%%%%%"] {
            for end in &ends {
                t.advance(&[b"\x1b", &[*slot][..], before.as_bytes(), &[*end], b"\x0e\x1bNa\xe1\x1bOb\x7f\xff\r"].concat());
            }
        }
    }
    let mut new = Terminal::new(SIZE, 10);
    new.go_on(&t.again(10));
    assert_eq!(new.again(10), t.again(10));
}
