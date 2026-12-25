//! The update against a server that stands in on this machine, with files that a key signed
//! which was made for these tests.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use super::{Package, Source, get, look, version};

/// All lists in one, each after a line with its name. The first is the public key.
const LISTS: &str = include_str!("signed/list");
const PACKAGE: &[u8] = b"This stands for a package.\n";
const OWN: [u32; 3] = [0, 8, 0];

enum Answer {
    File(Vec<u8>),
    /// Says that more follows than does.
    BreaksOff(Vec<u8>),
    To(String),
    Missing,
}

struct Server {
    from: String,
    heard: Arc<Mutex<Vec<String>>>,
}

/// Answers in turn, each once, and ends with the last.
fn server(answers: Vec<Answer>) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let from = format!("http://{}/", listener.local_addr().expect("an address"));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let told = heard.clone();
    std::thread::spawn(move || {
        for answer in answers {
            let (mut stream, _) = listener.accept().expect("somebody asks");
            let lines = BufReader::new(stream.try_clone().expect("the same")).lines().map_while(Result::ok).take_while(|l| !l.is_empty());
            told.lock().expect("whole").extend(lines);
            let (head, data) = match answer {
                Answer::File(data) => (format!("200 OK\r\nContent-Length: {}", data.len()), data),
                Answer::BreaksOff(data) => (format!("200 OK\r\nContent-Length: {}", data.len() + 100), data),
                Answer::To(place) => (format!("302 Found\r\nLocation: {place}\r\nContent-Length: 0"), Vec::new()),
                Answer::Missing => ("404 Not Found\r\nContent-Length: 9".into(), b"Not Found".into()),
            };
            // Whoever asks may have heard enough before the end.
            let _ = write!(stream, "HTTP/1.1 {head}\r\nConnection: close\r\n\r\n").and_then(|()| stream.write_all(&data));
        }
    });
    Server { from, heard }
}

fn key(name: &str) -> String {
    String::from_utf8(signed(name)).expect("text")
}

fn signed(name: &str) -> Vec<u8> {
    let (_, rest) = LISTS.split_once(&format!("== {name}\n")).expect(name);
    rest.split("\n== ").next().expect("one at least").as_bytes().to_vec()
}

fn folder(name: &str) -> crate::Trial {
    crate::Trial::new(&format!("update-{name}"))
}

/// What comes of a list of versions, if the last one seen was signed at 1500.
fn of(name: &str) -> Result<Option<Package>, String> {
    let server = server(vec![Answer::File(signed(name))]);
    let before = folder(name);
    std::fs::write(before.join("seen"), "1500").expect("written");
    look(&Source { from: &server.from, keys: &key("key") }, "linux-x86_64", OWN, &before).map(|n| n.map(|(_, package)| package))
}

#[test]
fn a_newer_version_is_found_and_fetched() {
    let server = server(vec![Answer::File(signed("good")), Answer::File(PACKAGE.into())]);
    let (source, folder) = (Source { from: &server.from, keys: &key("key") }, folder("found"));
    let (news, package) = look(&source, "linux-x86_64", OWN, &folder).expect("good").expect("newer");
    assert_eq!((news.version, news.security, news.says.len()), ([0, 9, 0], true, 2));
    let file = get(&source, &package, &folder).expect("whole");
    assert_eq!(std::fs::read(file).expect("there"), PACKAGE);
}

#[test]
fn what_minisign_itself_signed_is_read() {
    let news = super::read(&signed("by-minisign"), &key("key-minisign"), "windows-x86_64").expect("good");
    assert_eq!((news.version, news.security), ([0, 9, 0], false));
    assert!(super::read(&signed("by-minisign"), &key("key"), "windows-x86_64").is_err());
    // The young kind is good by its own key, and is not taken all the same.
    assert!(super::read(&signed("by-minisign2"), &key("key-minisign2"), "windows-x86_64").is_err());
}

#[test]
fn a_second_key_counts_once_the_first_has_named_it() {
    let folder = folder("second");
    let with = |name: &str| {
        let server = server(vec![Answer::File(signed(name))]);
        look(&Source { from: &server.from, keys: &key("key") }, "linux-x86_64", OWN, &folder)
    };
    assert!(with("other-key").is_err());
    with("names-other").expect("good");
    assert!(with("other-key").is_ok_and(|n| n.is_some()));
    // What another version learned is not this one's.
    let learned = std::fs::read_to_string(folder.join("keys")).expect("there");
    with("names-other").expect("good");
    std::fs::write(folder.join("keys"), learned.replacen(env!("CARGO_PKG_VERSION"), "0.0.1", 1)).expect("written");
    assert!(with("other-key").is_err());
}

#[test]
fn nobody_is_told_who_asks() {
    let server = server(vec![Answer::File(signed("good"))]);
    look(&Source { from: &server.from, keys: &key("key") }, "linux-x86_64", OWN, &folder("told")).expect("good");
    let heard = server.heard.lock().expect("whole").clone();
    let names: Vec<_> = heard.iter().skip(1).filter_map(|l| l.split(':').next()).map(str::to_lowercase).collect();
    assert_eq!((heard[0].as_str(), names), ("GET /ori-term.latest HTTP/1.1", vec!["host".to_string(), "accept".into()]));
}

#[test]
fn what_is_not_signed_by_us_counts_for_nothing() {
    for name in ["other-key", "old-way", "altered", "cut", "later-kind", "outside", "huge"] {
        assert!(of(name).is_err(), "{name}");
    }
}

#[test]
fn nothing_goes_back() {
    assert_eq!((of("same"), of("older")), (Ok(None), Ok(None)));
    assert!(of("earlier-list").is_err_and(|e| e == crate::words::OLD_LIST));
}

#[test]
fn a_system_without_a_package_is_told_so() {
    assert!(of("other-system").is_err_and(|e| e == crate::words::NO_PACKAGE));
    // It is none of their concern while they have the newest.
    let (server, folder) = (server(vec![Answer::File(signed("other-system"))]), folder("no-package"));
    assert!(look(&Source { from: &server.from, keys: &key("key") }, "linux-x86_64", [0, 9, 0], &folder).is_ok_and(|n| n.is_none()));
}

#[test]
fn a_package_that_is_not_as_signed_does_not_stay() {
    for name in ["other-sum", "larger", "smaller"] {
        let server = server(vec![Answer::File(signed(name)), Answer::File(PACKAGE.into())]);
        let (source, folder) = (Source { from: &server.from, keys: &key("key") }, folder(&format!("package-{name}")));
        let (_, package) = look(&source, "linux-x86_64", OWN, &folder).expect("good").expect("newer");
        assert!(get(&source, &package, &folder).is_err() && !folder.join(&package.name).exists(), "{name}");
    }
}

#[test]
fn a_connection_that_breaks_off_leaves_nothing() {
    let server = server(vec![Answer::File(signed("good")), Answer::BreaksOff(PACKAGE[..9].into())]);
    let (source, folder) = (Source { from: &server.from, keys: &key("key") }, folder("breaks"));
    let (_, package) = look(&source, "linux-x86_64", OWN, &folder).expect("good").expect("newer");
    assert!(get(&source, &package, &folder).is_err() && !folder.join(&package.name).exists());
}

#[test]
fn no_server_is_an_error_and_no_more() {
    // Nobody listens there once the listener is gone.
    let port = TcpListener::bind("127.0.0.1:0").expect("a port").local_addr().expect("an address").port();
    assert!(look(&Source { from: &format!("http://127.0.0.1:{port}/"), keys: &key("key") }, "linux-x86_64", OWN, &folder("nobody")).is_err());
}

/// The page is older than this program: what lies there may be from something else.
#[test]
fn a_page_without_a_list_of_ours_changes_nothing() {
    let sums = format!("{}  oriterm-v0.2.0-linux-x86_64.tar.gz\n", "0".repeat(64));
    for (name, answer) in [("missing", Answer::Missing), ("web", Answer::File(b"<!DOCTYPE html>\n<title>Releases</title>\n".into())), ("sums", Answer::File(sums.into())), ("empty", Answer::File(Vec::new()))] {
        let (server, folder) = (server(vec![answer]), folder(&format!("without-{name}")));
        std::fs::write(folder.join("seen"), "1500").expect("written");
        assert!(look(&Source { from: &server.from, keys: &key("key") }, "linux-x86_64", OWN, &folder).is_err(), "{name}");
        assert_eq!(std::fs::read_to_string(folder.join("seen")).expect("there"), "1500", "{name}");
        assert_eq!(server.heard.lock().expect("whole").iter().filter(|l| l.starts_with("GET ")).count(), 1, "{name}: it asks for nothing more");
    }
}

#[test]
fn a_page_leads_to_another_place_but_not_to_a_file_of_this_machine() {
    let there = server(vec![Answer::File(signed("good"))]);
    let here = server(vec![Answer::To(format!("{}elsewhere", there.from))]);
    assert!(look(&Source { from: &here.from, keys: &key("key") }, "linux-x86_64", OWN, &folder("leads")).is_ok_and(|n| n.is_some()));
    let own = folder("file");
    let good = own.join("good");
    std::fs::write(&good, signed("good")).expect("written");
    let here = server(vec![Answer::To(format!("file://{}", good.display()))]);
    assert!(look(&Source { from: &here.from, keys: &key("key") }, "linux-x86_64", OWN, &folder("from-file")).is_err());
}

#[test]
fn a_list_without_end_is_left() {
    let server = server(vec![Answer::File([signed("good"), vec![b'x'; 100_000]].concat())]);
    assert!(look(&Source { from: &server.from, keys: &key("key") }, "linux-x86_64", OWN, &folder("endless")).is_err());
}

#[test]
fn versions_are_three_numbers() {
    assert_eq!((version("0.10.2"), version("0.9"), version("0.9.0.1"), version("0.9.x"), version("0.+9.0")), (Some([0, 10, 2]), None, None, None, None));
    assert!(version("0.10.0") > version("0.9.9"));
}
