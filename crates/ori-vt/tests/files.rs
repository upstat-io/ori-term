//! Pictures that a program names in place of sending them. The files are made up here, as
//! the terminal has none.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::terminal::{Medium, Named};
use std::sync::{Arc, Mutex};

type Asked = Arc<Mutex<Vec<(String, Medium, u64, usize)>>>;

/// A terminal for which `/a` holds these bytes, and what was asked of it.
fn term(held: &[u8]) -> (Terminal, Asked) {
    let mut t = Terminal::new(Size { rows: 5, columns: 10 }, 0);
    let (held, asked) = (held.to_vec(), Asked::default());
    let told = asked.clone();
    t.read_files(Arc::new(move |named: &Named| {
        let name = String::from_utf8(named.name.clone()).unwrap();
        told.lock().unwrap().push((name.clone(), named.medium, named.offset, named.most));
        let data = held.get(named.offset as usize..)?;
        (name == "/a").then(|| data[..named.most.min(data.len())].to_vec())
    }));
    (t, asked)
}

fn send(t: &mut Terminal, keys: &str, data: &[u8]) -> String {
    t.advance(format!("\x1b_G{keys};{}\x1b\\", STANDARD.encode(data)).as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

const OK: &str = "\x1b_Gi=1;OK\x1b\\";
const BAD: &str = "\x1b_Gi=1;EBADF:Failed to read image file\x1b\\";

#[test]
fn a_named_file_is_read_as_far_as_it_is_needed() {
    let (mut t, asked) = term(&(0..40).collect::<Vec<u8>>());
    for (keys, medium) in [("t=f", Medium::File), ("t=t", Medium::Temporary), ("t=s", Medium::Shared)] {
        assert_eq!(send(&mut t, &format!("a=t,i=1,{keys},s=2,v=1"), b"/a"), OK);
        assert_eq!(asked.lock().unwrap().pop(), Some(("/a".into(), medium, 0, 8)));
    }
    assert_eq!(send(&mut t, "a=t,i=1,t=f,s=2,v=1,O=8,S=8", b"/a"), OK);
    assert_eq!(**t.graphics().image(1).unwrap().frame().pixels, *(8..16).collect::<Vec<u8>>());
    // The name may come in parts, a frame is read likewise and a question reads too.
    assert_eq!(send(&mut t, "a=t,i=1,t=f,s=2,v=1,m=1", b"") + &send(&mut t, "m=0", b"/a"), OK);
    assert_eq!(send(&mut t, "a=f,i=1,t=f,s=1,v=1", b"/a"), "\x1b_Gi=1,r=2;OK\x1b\\");
    assert_eq!(send(&mut t, "a=q,i=1,t=f,s=1,v=1", b"/a"), OK);
    assert_eq!(asked.lock().unwrap().len(), 4);
}

#[test]
fn every_failure_with_a_file_reads_the_same() {
    let (mut t, _) = term(&[7; 40]);
    for (keys, name) in [
        // Not there, too short, from after its end, no picture, and not packed.
        ("s=1,v=1", "/b"), ("s=9,v=9", "/a"), ("s=2,v=1,S=4", "/a"), ("s=1,v=1,O=99", "/a"), ("f=100", "/a"), ("s=1,v=1,o=z", "/a"), ("s=1,v=1", ""),
    ] {
        for action in ["t", "T", "q"] {
            assert_eq!(send(&mut t, &format!("a={action},i=1,t=f,{keys}"), name.as_bytes()), BAD, "{keys}");
        }
        assert_eq!(send(&mut t, &format!("a=t,i=1,t=f,q=1,{keys}"), name.as_bytes()), BAD);
        assert_eq!(send(&mut t, &format!("a=t,i=1,t=f,q=2,{keys}"), name.as_bytes()), "");
    }
    // A name that is too long is not looked for.
    assert!(send(&mut t, "a=t,i=1,t=f,s=1,v=1", &[b'a'; 2100]).contains("EFBIG"));
}

#[test]
fn nothing_is_read_for_what_was_written_down_before() {
    let (mut t, asked) = term(&[7; 40]);
    let command = format!("\x1b_Ga=T,i=1,t=t,s=1,v=1;{}\x1b\\", STANDARD.encode("/a"));
    t.print_again(command.as_bytes());
    t.go_on(command.as_bytes());
    assert!(asked.lock().unwrap().is_empty() && t.graphics().is_empty());
    // A reset leaves it able to read.
    t.advance(b"\x1bc");
    assert_eq!(send(&mut t, "a=t,i=1,t=f,s=1,v=1", b"/a"), OK);
}

#[test]
fn whether_files_are_read_is_told_to_who_asks() {
    let (mut t, _) = term(&[]);
    assert_eq!(send(&mut t, "a=q,i=1,e=t,t=f,S=5,O=2", b""), "\x1b_Gi=1,e=t,t=f,S=5,O=2;OK\x1b\\");
    let mut t = Terminal::new(Size { rows: 5, columns: 10 }, 0);
    assert_eq!(send(&mut t, "a=q,i=1,e=t,t=f,S=5,O=2", b""), "\x1b_Gi=1,e=t;OK\x1b\\");
}
