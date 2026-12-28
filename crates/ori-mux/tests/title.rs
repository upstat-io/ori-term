//! Titles of tabs out of what a person wrote and what programs say.

use ori_mux::title::{Fact, Form, Format, Formats, Known, LETTERS, MAX_FORMAT, MAX_PART, MAX_TITLE, Part, Ssh};

const ALL: Known = Known {
    program: Some("vim"),
    directory: Some("/home/ann/work/notes"),
    home: Some("/home/ann"),
    title: Some("notes.txt - VIM"),
    number: Some(3),
    user: Some("ann"),
    machine: Some("server.example.org"),
    port: Some(2222),
    command: Some("tail -f log"),
    superuser: Some(false),
    profile: Some("Work"),
};

fn fill(format: &str, known: &Known) -> String {
    Format::read(format).fill(known).unwrap_or_default()
}

/// What each of these formats gives.
fn check(known: &Known, cases: &[(&str, &str)]) {
    for (format, title) in cases {
        assert_eq!(fill(format, known), *title, "{format}");
    }
}

#[test]
fn the_list_has_every_letter_once_with_an_example_that_is_true() {
    let signs: String = LETTERS.iter().map(|l| l.sign).collect();
    assert_eq!(signs, "ndDw#uUhHcBp%");
    for letter in LETTERS {
        assert_eq!(LETTERS.iter().filter(|l| l.id == letter.id || l.part == letter.part).count(), 1);
        assert!(!letter.forms.is_empty());
        assert_eq!(fill(&format!("%{}", letter.sign), &ALL), letter.example, "{}", letter.id);
    }
    let offered = |form| LETTERS.iter().filter(|l| l.forms.contains(&form)).map(|l| l.sign).collect::<String>();
    assert_eq!((offered(Form::Local), offered(Form::Remote)), ("ndDw#uhBp%".into(), "dDw#uUhHcp%".into()));
}

#[test]
fn every_known_letter_is_replaced_and_none_is_left() {
    // Konsole 456627 and 457201: `%n` stood in the title after a folder that was put in.
    let home = Known { directory: Some("/home/ann"), program: Some("zsh"), ..ALL };
    check(&home, &[("%d : %n", "~ : zsh"), ("%n%n %n", "zshzsh zsh"), ("%B %n", "$ zsh")]);
    check(&ALL, &[("%#: %d (%p)", "3: notes (Work)"), ("%U%h %c", "ann@server tail -f log"), ("(%u) %H", "(ann) server.example.org:2222")]);
    assert_eq!(fill("%B", &Known { superuser: Some(true), ..ALL }), "#");
}

#[test]
fn letters_that_mean_nothing_stand_as_typed() {
    check(&ALL, &[
        ("%x %n", "%x vim"),
        ("%N", "%N"),
        ("100%", "100%"),
        ("%", "%"),
        ("%%n", "%n"),
        ("%%%n", "%vim"),
        ("%é%日", "%é%日"),
        ("%(%n%)", "%(vim%)"),
        ("Server", "Server"),
    ]);
}

#[test]
fn letters_that_mean_nothing_are_told_once_each() {
    for (format, unknown) in [
        ("%x %n (%N) %x", "xN"),
        ("%(%n%)", "()"),
        ("%n%% %#", ""),
        ("%%x", ""),
        ("100% sure 100%", ""),
        ("%\u{301}", ""),
        ("", ""),
    ] {
        assert_eq!(Format::read(format).unknown().iter().collect::<String>(), unknown, "{format}");
    }
}

#[test]
fn a_format_keeps_what_was_typed() {
    for text in ["%d : %n", " (%x %% ", "", "日 %w"] {
        assert_eq!(Format::read(text).text(), text);
    }
    assert_eq!(Format::read("a\u{1b}\nb").text(), "a b");
    assert_eq!(Format::read(&"é".repeat(MAX_FORMAT + 1)).text(), "é".repeat(MAX_FORMAT));
}

#[test]
fn a_tab_goes_by_its_own_format_first_for_each_form_by_itself() {
    let formats = |local: &str, remote: &str| Formats { local: Format::read(local), remote: Format::read(remote) };
    for (own, usual, chosen) in [
        (("", ""), ("", ""), ("", "")),
        (("a", "b"), ("c", "d"), ("a", "b")),
        (("a", ""), ("c", "d"), ("a", "d")),
        (("", "b"), ("c", "d"), ("c", "b")),
        (("a", ""), ("c", ""), ("a", "a")),
        (("", ""), ("c", ""), ("c", "c")),
        (("", "b"), ("", ""), ("", "b")),
    ] {
        let (own, usual) = (formats(own.0, own.1), formats(usual.0, usual.1));
        let of = |form| own.chosen(&usual, form).map_or("", Format::text);
        assert_eq!((of(Form::Local), of(Form::Remote)), chosen, "{own:?} over {usual:?}");
    }
    assert!(formats("", "").is_empty() && !formats("", "b").is_empty() && !formats("a", "").is_empty());
}

#[test]
fn a_folder_keeps_its_whole_name() {
    let of = |directory, home| {
        let known = Known { directory: Some(directory), home, ..Known::default() };
        (fill("%d", &known), fill("%D", &known))
    };
    let ann = Some("/home/ann");
    for (path, home, short, long) in [
        // Konsole 190281.
        ("/tmp", ann, "tmp", "/tmp"),
        ("/usr/bin", ann, "bin", "/usr/bin"),
        ("/", ann, "/", "/"),
        ("//", ann, "//", "//"),
        ("/tmp/", ann, "tmp", "/tmp"),
        ("/home/ann", ann, "~", "~"),
        ("/home/ann/", Some("/home/ann/"), "~", "~"),
        ("/home/ann/a b", ann, "a b", "~/a b"),
        ("/home/anna", ann, "anna", "/home/anna"),
        ("/srv", Some("/"), "srv", "/srv"),
        ("/srv", None, "srv", "/srv"),
        (r"/a\b", None, r"a\b", r"/a\b"),
        (r"C:\", Some(r"C:\Users\ann"), r"C:\", r"C:\"),
        (r"c:\users\Ann\work", Some(r"C:\Users\ann"), "work", r"~\work"),
        ("C:/Users/ann/work/", None, "work", "C:/Users/ann/work"),
        (r"\\host\share", None, "share", r"\\host\share"),
        ("é:", None, "é:", "é:"),
        ("", None, "", ""),
    ] {
        assert_eq!(of(path, home), (short.into(), long.into()), "{path}");
    }
}

#[test]
fn a_machine_has_a_short_name_unless_it_is_an_address() {
    for (machine, port, short, long) in [
        ("server.example.org", None, "server", "server.example.org"),
        ("server.example.org", Some(22), "server", "server.example.org"),
        ("server", Some(2222), "server", "server:2222"),
        ("192.0.2.7", Some(2222), "192.0.2.7", "192.0.2.7:2222"),
        ("2001:db8::1", None, "2001:db8::1", "2001:db8::1"),
        ("fe80::1.2%eth0", Some(2222), "fe80::1.2%eth0", "[fe80::1.2%eth0]:2222"),
        (".odd", None, ".odd", ".odd"),
        ("", Some(2222), "", ""),
    ] {
        let known = Known { machine: Some(machine), port, ..Known::default() };
        assert_eq!((fill("%h", &known), fill("%H", &known)), (short.into(), long.into()), "{machine}");
    }
}

#[test]
fn what_is_empty_takes_its_separator_with_it() {
    let no_program = Known { program: None, ..ALL };
    check(&no_program, &[
        ("%d : %n", "notes"),
        ("%n : %d", "notes"),
        ("%u : %n : %d", "ann : notes"),
        // The text that leads to what stands is the one that stays.
        ("%d : %n - %u", "notes - ann"),
        ("%d : %n (%u)", "notes (ann)"),
        ("%d : %n%u", "notes : ann"),
        ("%n", ""),
        ("%n%n - %n", ""),
        ("%d in %n", "notes"),
    ]);
    check(&Known { user: None, ..ALL }, &[("%U%h %c", "server tail -f log"), ("%u@%h:%d", "server:notes")]);
    check(&Known { user: None, command: None, ..ALL }, &[("%U%h %c", "server")]);
    check(&Known { directory: None, program: None, ..ALL }, &[("%u : %d : %n : %h", "ann : server"), ("%d : %n", "")]);
    // What holds nothing that is seen is empty too.
    for nothing in ["", " \t", "\u{1b}\u{202e}", "\u{3164}", "\u{200d}\u{fe0f}"] {
        check(&Known { program: Some(nothing), ..ALL }, &[("%d : %n", "notes")]);
    }
}

#[test]
fn brackets_come_and_go_with_what_is_in_them() {
    let known = Known { user: None, program: None, ..ALL };
    check(&known, &[
        ("(%u) %h", "server"),
        ("%h (%u)", "server"),
        ("%h [%u] {%n} <%u> \"%n\"", "server"),
        ("%h (%u@%n) %d", "server notes"),
        ("(%u@%h) %d", "(server) notes"),
        ("(as %u) %h", "server"),
        ("((%u) %h)", "(server)"),
        ("([%u] [%n]) %h", "server"),
        ("%d \"%h\"", "notes \"server\""),
    ]);
    // Those without a partner, or with nothing but words inside, are words.
    check(&known, &[
        ("%h :)", "server :)"),
        ("%h (it) %d", "server (it) notes"),
        ("%h (it) %n", "server"),
        ("%d > %h", "notes > server"),
        ("%d > %n", "notes"),
        ("(%h", "(server"),
        ("%h)", "server)"),
        (")%h(", ")server("),
        ("(%h]", "(server]"),
        ("([%h)", "([server)"),
        ("(\"%h)\"", "(\"server)\""),
        ("()", "()"),
    ]);
}

#[test]
fn words_at_the_ends_stand_if_any_part_does() {
    // Konsole 529572.
    let known = Known { title: None, port: None, ..ALL };
    check(&known, &[
        ("my prefix %w : (%u) %H", "my prefix (ann) server.example.org"),
        ("work: %w %d!", "work: notes!"),
        ("work: %d %w!", "work: notes!"),
        ("work: %w", ""),
        ("  %d  ", "notes"),
    ]);
}

#[test]
fn a_format_without_anything_to_show_gives_no_title() {
    for format in ["", "   ", "\u{202e}", "%n", "a %n"] {
        assert_eq!(Format::read(format).fill(&Known::default()), None, "{format:?}");
    }
    assert!(Format::read("").is_empty() && Format::default().is_empty() && !Format::read("%n").is_empty());
    assert_eq!(Format::default().fill(&ALL), None);
}

#[test]
fn a_format_says_what_it_hangs_on() {
    let facts = [Fact::Program, Fact::Directory, Fact::Title, Fact::Number, Fact::User, Fact::Machine, Fact::Port, Fact::Command, Fact::Superuser, Fact::Profile];
    let needs = |format: &str| {
        let format = Format::read(format);
        facts.into_iter().filter(|f| format.needs(*f)).collect::<Vec<_>>()
    };
    assert_eq!(needs("%d : %n"), [Fact::Program, Fact::Directory]);
    assert_eq!(needs("%h"), [Fact::Machine]);
    assert_eq!(needs("(%U) [%H]"), [Fact::User, Fact::Machine, Fact::Port]);
    assert_eq!(needs("%w %# %c %B %p"), [Fact::Title, Fact::Number, Fact::Command, Fact::Superuser, Fact::Profile]);
    assert_eq!(needs("%%n %x words"), []);

    // Without what it does not need, the title is the same.
    for letter in LETTERS {
        let format = Format::read(&format!("%{}", letter.sign));
        let given = |fact| format.needs(fact);
        let known = Known {
            program: ALL.program.filter(|_| given(Fact::Program)),
            directory: ALL.directory.filter(|_| given(Fact::Directory)),
            home: ALL.home.filter(|_| given(Fact::Directory)),
            title: ALL.title.filter(|_| given(Fact::Title)),
            number: ALL.number.filter(|_| given(Fact::Number)),
            user: ALL.user.filter(|_| given(Fact::User)),
            machine: ALL.machine.filter(|_| given(Fact::Machine)),
            port: ALL.port.filter(|_| given(Fact::Port)),
            command: ALL.command.filter(|_| given(Fact::Command)),
            superuser: ALL.superuser.filter(|_| given(Fact::Superuser)),
            profile: ALL.profile.filter(|_| given(Fact::Profile)),
        };
        assert_eq!(format.fill(&known), format.fill(&ALL), "{}", letter.id);
        assert!(letter.part == Part::Percent || known != Known::default());
    }
}

#[test]
fn what_a_program_says_is_never_read_as_a_format() {
    let hostile = Known { title: Some("%u (%d %# $(id) `id` \\(id) %%"), program: Some("%w"), ..ALL };
    check(&hostile, &[("%w", "%u (%d %# $(id) `id` \\(id) %%"), ("%n : %d", "%w : notes"), ("(%n)", "(%w)")]);
}

#[test]
fn nothing_put_in_can_disguise_a_title() {
    let of = |title: &str| fill("%w", &Known { title: Some(title), ..Known::default() });
    assert_eq!(of("cod\u{202e}fdp.exe"), "codfdp.exe");
    assert_eq!(of("a\u{1b}]0;b\u{7}c\u{9b}d"), "a]0;bcd");
    assert_eq!(of("\n a\tb\r\nc\u{2028}d "), "a b  c d");
    for mark in ['\0', '\u{61c}', '\u{200b}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{2066}', '\u{2069}', '\u{feff}', '\u{7f}'] {
        assert_eq!(of(&format!("a{mark}b")), "ab", "{mark:?}");
        assert_eq!(fill(&format!("a{mark}%{mark}n"), &ALL), "avim", "{mark:?}");
    }
    // These belong in ordinary text.
    for text in ["👩\u{200d}💻 ❤\u{fe0f}", "می\u{200c}خواهم", "שלום", "日本"] {
        assert_eq!(of(text), text);
    }
}

#[test]
fn what_is_long_is_cut_between_characters() {
    let of = |format, text: &str| {
        let title = fill(format, &Known { title: Some(text), directory: Some(text), ..Known::default() });
        assert!(title.chars().count() <= if format.len() == 2 { MAX_PART } else { MAX_TITLE });
        title
    };
    let whole = "日".repeat(MAX_PART);
    assert_eq!(of("%w", &whole), whole);
    assert_eq!(of("%w", &(whole + "日")), "日".repeat(MAX_PART - 1) + "…");
    // Of a path the end is kept.
    assert_eq!(of("%D", &format!("/{}/end", "a".repeat(MAX_PART))), format!("…{}/end", "a".repeat(MAX_PART - 5)));
    // An accent and a joined emoji are not parted from what they belong to.
    let fits = "a".repeat(MAX_PART - 2);
    assert_eq!(of("%w", &format!("{fits}e\u{301}bc")), format!("{fits}…"));
    assert_eq!(of("%w", &format!("{}👩\u{200d}💻bc", &fits[1..])), format!("{}…", &fits[1..]));
    assert!(of("%w", &format!("a{}", "\u{301}".repeat(9999))).starts_with('a'));

    assert_eq!(of("%w%w%w", &"é".repeat(MAX_PART)), "é".repeat(MAX_TITLE - 1) + "…");
    assert_eq!(fill(&"a".repeat(MAX_FORMAT * 9), &ALL).len(), MAX_FORMAT);
}

fn ssh(line: &str) -> Ssh {
    Ssh::read(&line.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>())
}

fn goes(user: &str, machine: &str, port: u16, command: &str) -> Ssh {
    let text = |t: &str| Some(t.to_string()).filter(|t| !t.is_empty());
    Ssh { user: text(user), machine: text(machine), port: Some(port).filter(|p| *p != 0), command: text(command) }
}

#[test]
fn the_command_line_of_ssh_says_where_it_goes() {
    for (line, user, machine, port, command) in [
        ("host", "", "host", 0, ""),
        ("ann@host.example.org", "ann", "host.example.org", 0, ""),
        ("-l ann -p 2222 host", "ann", "host", 2222, ""),
        ("-lann -p2222 host", "ann", "host", 2222, ""),
        ("host -l ann -p 2222", "ann", "host", 2222, ""),
        ("-p 2222 host -v top -i 50", "", "host", 2222, "top -i 50"),
        ("-vvAtp 2222 host", "", "host", 2222, ""),
        ("-4tlann host", "ann", "host", 0, ""),
        // The first one counts.
        ("-l ann bob@host -l eve -p 1 -p 2", "ann", "host", 1, ""),
        ("ann@host -l bob", "ann", "host", 0, ""),
        ("-o User=ann -oPort=2222 host", "ann", "host", 2222, ""),
        ("-o user=ann -o PORT=2222 -o UserKnownHostsFile=x host", "ann", "host", 2222, ""),
        ("-- host -l ann", "", "host", 0, "-l ann"),
        ("host -- -x", "", "host", 0, "-x"),
        ("-t host tmux attach", "", "host", 0, "tmux attach"),
        ("ann@corp@host", "ann@corp", "host", 0, ""),
        (r"CORP\ann@host", r"CORP\ann", "host", 0, ""),
        ("ssh://ann@host:2222", "ann", "host", 2222, ""),
        ("ssh://host/", "", "host", 0, ""),
        ("ssh://ann%40corp;x=y@host:2222/ top", "ann@corp", "host", 2222, "top"),
        ("ssh://ann:secret@host", "ann", "host", 0, ""),
        ("ssh://ann@[2001:db8::1]:2222", "ann", "2001:db8::1", 2222, ""),
        ("ssh://[::1]", "", "::1", 0, ""),
        ("ann@2001:db8::1", "ann", "2001:db8::1", 0, ""),
        ("ann@[::1]", "ann", "::1", 0, ""),
        ("-p 0 host", "", "host", 0, ""),
        ("-p 99999 host", "", "host", 0, ""),
        ("-V", "", "", 0, ""),
        ("-p", "", "", 0, ""),
        ("", "", "", 0, ""),
    ] {
        assert_eq!(ssh(line), goes(user, machine, port, command), "{line}");
    }
    for user in ["User ann", " User = ann ", "User=\"ann\" ", "uSER\tann"] {
        assert_eq!(Ssh::read(&["-o", user, "host"]), goes("ann", "host", 0, ""), "{user}");
    }
}

#[test]
fn what_ssh_is_told_to_run_is_not_printed() {
    let told = format!("{:?}", ssh("ann@host login --password hush"));
    assert!(told.contains("ann") && told.contains("host") && !told.contains("hush"), "{told}");
}

#[test]
fn the_value_of_an_option_of_ssh_is_not_taken_for_the_machine() {
    // As in the call of `getopt` in OpenSSH's `ssh.c`.
    for letter in "1246ACGKMNTVXYZafgknqstvxy".chars() {
        assert_eq!(ssh(&format!("-{letter} host word")), goes("", "host", 0, "word"), "{letter}");
    }
    for letter in "BDEFIJLOPQRSWbceimow".chars() {
        assert_eq!(ssh(&format!("-{letter} value host")), goes("", "host", 0, ""), "{letter}");
        assert_eq!(ssh(&format!("-{letter}value host")), goes("", "host", 0, ""), "{letter}");
    }
}

#[test]
fn where_ssh_goes_stands_in_the_title() {
    let title = |line: &str| {
        let ssh = ssh(line);
        let known = Known { user: ssh.user.as_deref(), machine: ssh.machine.as_deref(), port: ssh.port, command: ssh.command.as_deref(), ..Known::default() };
        ["(%u) %H", "%U%h %c"].map(|f| fill(f, &known))
    };
    assert_eq!(title("host.example.org"), ["host.example.org", "host"]);
    assert_eq!(title("-p 2222 ann@host.example.org top"), ["(ann) host.example.org:2222", "ann@host top"]);
    assert_eq!(title(""), ["", ""]);
    // A long command is cut, and says so.
    assert!(title(&format!("host {}", "a ".repeat(9999)))[1].ends_with('…'));
}

/// xorshift64*
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % limit as u64) as usize
    }

    fn text(&mut self, from: &[&str], most: usize) -> String {
        (0..self.below(most + 1)).map(|_| from[self.below(from.len())]).collect()
    }
}

const PIECES: [&str; 44] = [
    "%", "%n", "%d", "%D", "%w", "%#", "%u", "%U", "%h", "%H", "%c", "%B", "%p", "%%", "%x", "(", ")", "[", "]", "{", "}", "<", ">", "\"", " ", " : ", "@", "/", "\\", "C:\\", ".", "é", "日", "\u{301}", "\u{200d}", "👩", "\u{202e}", "\u{2066}", "\0", "\u{1b}", "\n", "\u{3164}", "\u{feff}", "-",
];
const WORDS: [&str; 20] = ["-", "--", "-l", "-p", "-o", "User=", "Port=", "\"", "=", "@", "ssh://", "[", "]", ":", "22", "%4", "%zz", "é", "\u{202e}", " "];

#[test]
fn no_format_and_no_part_does_harm() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for round in 0..40_000 {
        // Now and then far more than is allowed.
        let most = if round % 100 == 0 { 600 } else { 14 };
        let format = random.text(&PIECES, most);
        let texts: Vec<Option<String>> = (0..8).map(|_| (random.below(3) > 0).then(|| random.text(&PIECES, most))).collect();
        let text = |n: usize| texts[n].as_deref();
        let known = Known {
            program: text(0),
            directory: text(1),
            home: text(2),
            title: text(3),
            number: (random.below(2) == 0).then_some(round),
            user: text(4),
            machine: text(5),
            port: (random.below(2) == 0).then_some(2222),
            command: text(6),
            superuser: [None, Some(true), Some(false)][random.below(3)],
            profile: text(7),
        };
        if let Some(title) = Format::read(&format).fill(&known) {
            assert!(!title.is_empty() && title.trim() == title && title.chars().count() <= MAX_TITLE, "{format:?} {known:?}");
            assert!(!title.contains(|c: char| c.is_control() || "\u{202e}\u{2066}\u{feff}".contains(c)), "{format:?} {known:?}");
        }

        let arguments: Vec<String> = (0..random.below(6)).map(|_| random.text(&WORDS, 5)).collect();
        let ssh = Ssh::read(&arguments);
        assert!(ssh.command.is_none() || ssh.machine.is_some(), "{arguments:?}");
    }
}

#[test]
fn separators_stand_only_between_what_stands_and_brackets_only_in_pairs() {
    let mut random = Random(7);
    let values = ["n", "t", "u", "c", "p"];
    for _ in 0..20_000 {
        // Parts one after another, some in brackets, with a text of its own before each but the first.
        let shown: Vec<bool> = (0..5).map(|_| random.below(2) == 0).collect();
        let (mut format, mut expected) = (String::new(), String::new());
        for (n, letter) in ["%n", "%w", "%u", "%c", "%p"].into_iter().enumerate() {
            let (open, close) = [("", ""), ("(", ")"), ("[", "]")][random.below(3)];
            let separator = [" ", " : ", "/", " - "][random.below(4)];
            if n > 0 {
                format += separator;
            }
            format += &format!("{open}{letter}{close}");
            if shown[n] {
                if !expected.is_empty() {
                    expected += separator;
                }
                expected += &format!("{open}{}{close}", values[n]);
            }
        }
        let part = |n: usize| shown[n].then_some(values[n]);
        let known = Known { program: part(0), title: part(1), user: part(2), command: part(3), profile: part(4), ..Known::default() };
        assert_eq!(fill(&format, &known), expected, "{format} {shown:?}");
    }
}
