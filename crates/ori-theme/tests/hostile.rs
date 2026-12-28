//! Theme files come from strangers. Whatever is in one, reading it ends soon, takes
//! little memory, and says so when it cannot be read.

#[allow(dead_code)]
#[path = "formats.rs"]
mod formats;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use formats::{SAMPLES, sample};
use ori_theme::{Error, Format, export, import, import_all, import_as};
use std::time::{Duration, Instant};

/// Far more than any of these takes, and far less than work that grows with the
/// square of the size would.
const PATIENCE: Duration = Duration::from_secs(20);

/// The time that a processor spent on this thread, so that a busy machine fails nothing. Where
/// the system has no file that says it, the clock has to do.
fn spent(start: Instant) -> Duration {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").ok();
    let nanos = own.and_then(|s| s.split(' ').next()?.parse().ok());
    nanos.map_or_else(|| start.elapsed(), Duration::from_nanos)
}

fn soon(what: &str, bytes: &[u8]) -> Result<Vec<ori_theme::Scheme>, Error> {
    let start = Instant::now();
    let before = spent(start);
    let result = import(None, bytes);
    let took = spent(start).saturating_sub(before);
    assert!(took < PATIENCE, "{what} took {took:?}");
    if let Ok(schemes) = &result {
        for scheme in schemes {
            assert!(serde_json::from_str::<serde_json::Value>(&export(scheme)).is_ok(), "{what}");
            let shown = scheme.notes.iter().chain([&scheme.name]).chain(&scheme.author);
            assert!(shown.clone().all(|t| t.len() < 2000 && !t.chars().any(char::is_control)), "{what}");
        }
    }
    result
}

/// The same numbers in every run, so that a failure can be found again.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }
}

#[test]
fn broken_copies_of_every_sample() {
    const PIECES: [&[u8]; 22] = [
        b"{", b"}", b"[", b"]", b"(", b")", b"\"", b"'", b"<", b">", b"\\", b"\0", b"\xff", b"\xe2\x80", b"&a ", b"*a", b"=", b":", b"\n", b"-1", b"99999999999999999999", b"\xc3\xa9",
    ];
    let mut dice = Dice(0x9e37_79b9_7f4a_7c15);
    for (format, text) in SAMPLES {
        let whole = sample(*format, text);
        for round in 0..300 {
            let mut bytes = whole.clone();
            for _ in 0..1 + round % 4 {
                let at = dice.roll(bytes.len());
                match dice.roll(6) {
                    0 => bytes.truncate(at),
                    1 if !bytes.is_empty() => bytes[at] ^= 1 << dice.roll(8),
                    2 => drop(bytes.splice(at..at, PIECES[dice.roll(PIECES.len())].iter().copied())),
                    3 => drop(bytes.drain(at..(at + dice.roll(40)).min(bytes.len()))),
                    4 => {
                        let end = (at + dice.roll(200)).min(bytes.len());
                        let copy = bytes[at..end].to_vec();
                        let to = dice.roll(bytes.len());
                        bytes.splice(to..to, copy);
                    }
                    _ if !bytes.is_empty() => bytes[at] = dice.roll(256) as u8,
                    _ => {}
                }
            }
            let _ = soon(format.label(), &bytes);
            let _ = import_as(*format, Some("x"), &bytes);
        }
    }
}

#[test]
fn one_piece_repeated() {
    let pieces = [
        "[", "{", "(", "<", "\"", "'", "`", "]", "&", "*", "- ", "-\n", "[[", "[a]\n", "a=", "a:", "a: ", "a: {", "{a:", "[a]", "=\n", "a=1\n", "#define a a\n", "a*b: c\n", "]1", "]4;", "]4;1;#fff",
        "&a [", "*a ", "a: &a [*a]\n", "<dict>", "<key>", "<!--", "<![CDATA[", "<!x[", "&amp;", "/*", "//", "{a", "const a={", "const a={b:c ", "const a='", "a.", "[a.a.a]\n", "a.a.a=1\n", "a = [", "\\", "\u{e9}", "\t", "? ", "|\n", "%", "!a ", "\"\\u", "color1 ",
        "return {", "{{", "}}", "([", "x{", "palette=1=\n", "palette 1", "colors:\n ", "-1,", "\r", "\u{feff}",
    ];
    for piece in pieces {
        for start in ["", "a: ", "a = ", "module.exports = {", "<plist>", "<plist><dict>", "return ", "{\"a\":", "colors:\n  "] {
            let text = start.to_string() + &piece.repeat((64 << 10) / piece.len());
            let _ = soon(&format!("{start}{piece}…"), text.as_bytes());
        }
    }
}

#[test]
fn large_files_are_refused_or_read_in_time() {
    assert_eq!(import(None, &vec![b' '; ori_theme::MOST_BYTES + 1]), Err(Error::TooBig));
    for piece in ["color1 #ffffff\n", "color1=#ffffff\n", "a: b\n", "{\"a\":[1,2,3]},", "[x]\ncolor1=#fff\n", "background #000\nforeground #fff\n", "]4;1;#ffffff;", "a.b.c.d.e.f = 1\n"] {
        let _ = soon(piece, piece.repeat(ori_theme::MOST_BYTES / piece.len()).as_bytes());
    }
}

/// Each step doubles what came before: a kilobyte that would fill a machine.
#[test]
fn small_files_that_unfold() {
    let steps = |first: &str, step: &dyn Fn(usize) -> String| (1..60).fold(first.to_string(), |text, i| text + &step(i));
    let yaml = steps("a0: &a0 [x, x]\n", &|i| format!("a{i}: &a{i} [*a{0}, *a{0}]\n", i - 1));
    assert!(soon("yaml", yaml.as_bytes()).is_err());
    let merged = steps("a0: &a0 {x: y}\n", &|i| format!("a{i}: &a{i} {{b: *a{0}, c: *a{0}}}\n", i - 1));
    assert!(soon("yaml maps", merged.as_bytes()).is_err());

    let entities = steps("<?xml version=\"1.0\"?><!DOCTYPE plist [<!ENTITY a0 \"xx\">", &|i| format!("<!ENTITY a{i} \"&a{0};&a{0};\">", i - 1));
    let xml = entities + "]><plist><dict><key>Background Color</key><string>&a59;</string></dict></plist>";
    assert!(soon("xml", xml.as_bytes()).is_err());

    let script = steps("const a0 = {x: 'y'}\n", &|i| format!("const a{i} = {{x: a{0}, y: a{0}}}\n", i - 1));
    assert!(soon("script", (script + "module.exports = {config: a59}").as_bytes()).is_err());

    // A binary list whose arrays hold the next one many times.
    let mut objects: Vec<Vec<u8>> = (0..30u8).map(|i| [vec![0xa8], vec![i + 1; 8]].concat()).collect();
    objects.push(vec![0x51, b'x']);
    assert!(soon("binary list", &formats::binary_list(&objects)).is_err());
    // And one that holds itself.
    assert!(soon("binary list", &formats::binary_list(&[vec![0xa1, 0]])).is_err());
}

/// A list may hold others as bytes. What reading them costs counts for the file, not for each.
#[test]
fn lists_within_a_list_share_its_limit() {
    let mut objects: Vec<Vec<u8>> = (0..30u8).map(|i| [vec![0xa8], vec![i + 1; 8]].concat()).collect();
    objects.push(vec![0x51, b'x']);
    let inner = formats::binary_list(&objects);
    let sized = |mark: u8, length: usize| [vec![mark, 0x11], (length as u16).to_be_bytes().to_vec()].concat();
    // One object of bytes, named a thousand times.
    let outer = formats::binary_list(&[[sized(0xaf, 1000), vec![1; 1000]].concat(), [sized(0x4f, inner.len()), inner.clone()].concat()]);
    assert!(soon("binary lists in a binary list", &outer).is_err());
    let element = format!("<data>{}</data>", STANDARD.encode(&inner));
    let xml = format!("<?xml version=\"1.0\"?><plist><array>{}</array></plist>", element.repeat(1000));
    assert!(soon("binary lists in XML", xml.as_bytes()).is_err());
}

/// A long text with a short name, and the name written many times: a few hundred KB that would
/// fill the memory if each use were a free copy.
#[test]
fn long_texts_count_each_time_they_are_named() {
    let long = "x".repeat(100_000);
    let yaml = format!("background: '#000000'\nforeground: '#ffffff'\nlong: &long '{long}'\nmore: [{}]\n", "*long, ".repeat(2000));
    let script = format!("const long = '{long}'\nmodule.exports = {{config: {{foregroundColor: '#ffffff', backgroundColor: '#000000', more: [{}]}}}}\n", "long, ".repeat(2000));
    let resources = format!("#define long {long}\n{}*foreground: #ffffff\n*background: #000000\n", "*x: long\n".repeat(2000));
    let taken: Vec<Format> = [(Format::Warp, yaml), (Format::Hyper, script), (Format::Xresources, resources)]
        .into_iter()
        .filter(|(format, text)| import_as(*format, None, text.as_bytes()).is_ok())
        .map(|(format, _)| format)
        .collect();
    assert_eq!(taken, []);
}

/// Each bracket of such a script is a mistake, and none may cost a walk through the file.
#[test]
fn scripts_full_of_mistakes() {
    let _ = soon("script", ("module.exports".to_string() + &"{;".repeat(ori_theme::MOST_BYTES / 2 - 7)).as_bytes());
}

/// Colors that name other entries, in many schemes, beside a long list to look through.
#[test]
fn many_schemes_beside_a_long_list() {
    let schemes = "{\"foreground\":\"a\",\"background\":\"b\"},".repeat(2000);
    let _ = soon("schemes", format!("{{\"schemes\":[{schemes}],\"more\":[{}]}}", "1,".repeat(380_000)).as_bytes());
}

#[test]
fn the_largest_number_has_none_after_it() {
    let _ = soon("numbers", format!("\x1b]{};#ffffff;#000000;#ff0000\x07", usize::MAX).as_bytes());
}

#[test]
fn programs_are_stopped() {
    let long = "x = string.rep('x', 1e9) return {background = x}";
    for text in [
        "while true do end return {}",
        "local function f() return f() end return {a = f()}",
        "local t = {} while true do t[#t + 1] = {} end return t",
        "local s = 'x' while true do s = s .. s end return {s}",
        "return {a = string.rep('a', 1e8):find(string.rep('a?', 5000) .. 'b')}",
        "for _, x in ipairs(require 'wezterm') do end return {}",
        "for k in pairs(require('wezterm').x.y) do end return {}",
        "local ok = pcall(function() while true do end end) while true do end return {}",
        "return setmetatable({}, {__index = function(t) return t.x end, __pairs = function() while true do end end}) , {}",
        long,
    ] {
        let _ = soon(text, text.as_bytes());
        let _ = import_as(Format::WezTerm, None, text.as_bytes());
    }
    let itself = "local t = {foreground = '#ffffff', background = '#000000', ansi = {'red', 'red', 'red', 'red', 'red', 'red', 'red', 'red'}} t.colors = t return t";
    assert!(import_as(Format::WezTerm, None, itself.as_bytes()).is_ok());
}

#[test]
fn a_program_reaches_nothing() {
    for reach in ["io.open('/etc/hostname')", "os.getenv('HOME')", "os.execute('true')", "load('return 1')", "dofile('/etc/hostname')", "require('os').getenv('HOME')", "debug", "package.loaded"] {
        let text = format!("local got = {reach} return {{colors = {{foreground = '#010203', background = '#040506', cursor_bg = '#070809', selection_bg = type(got) == 'string' and '#ff0000' or '#0a0b0c'}}}}");
        if let Ok(schemes) = import_as(Format::WezTerm, None, text.as_bytes()) {
            assert_eq!(schemes[0].selection_background, [10, 11, 12], "{reach}");
        }
    }
}

#[test]
fn names_cannot_act() {
    let text = "{\"name\": \"a\\u001b]0;x\\u0007b\\u202ec\\u0085\\n\", \"author\": \"\\u0000\\u200bd\", \"foreground\": \"#ffffff\", \"background\": \"#000000\", \"black\": \"#000000\", \"red\": \"#ff0000\", \"theme\\u001b[31m\": \"#123456\"}";
    let scheme = &import(None, text.as_bytes()).unwrap()[0];
    assert_eq!((scheme.name.as_str(), scheme.author.as_deref()), ("a]0;xbc", Some("d")));
    assert!(!scheme.notes.concat().contains('\u{1b}'), "{:?}", scheme.notes);
    let long = format!("{{\"name\": \"{}\", \"foreground\": \"#fff\", \"background\": \"#000\", \"red\": \"#f00\", \"blue\": \"#00f\"}}", "x".repeat(100_000));
    assert_eq!(import(None, long.as_bytes()).unwrap()[0].name.len(), 100);
}

#[test]
fn a_folder_goes_on_after_a_bad_file() {
    let good = sample(Format::Kitty, SAMPLES.iter().find(|s| s.0 == Format::Kitty).unwrap().1);
    let files: [(&str, &[u8]); 5] = [("a.conf", &good), ("b.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"), ("c.toml", b"[colors"), ("", b""), ("d.conf", &good)];
    let outcomes = import_all(files);
    assert_eq!(outcomes.iter().map(|(name, o)| (*name, o.is_ok())).collect::<Vec<_>>(), [("a.conf", true), ("b.png", false), ("c.toml", false), ("", false), ("d.conf", true)]);
    assert!(matches!(outcomes[2].1, Err(Error::Broken { what: "TOML", .. })), "{:?}", outcomes[2].1);
}
