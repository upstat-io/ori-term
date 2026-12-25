//! Pictures that move, by a clock that the test holds.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::grid::Size;
use std::time::{Duration, Instant};

struct Film {
    t: Terminal,
    start: Instant,
}

impl Film {
    /// A picture of one pixel with so many frames, whose red is their number.
    fn new(frames: u8) -> Self {
        let size = Size { rows: 5, columns: 10 };
        let mut t = Terminal::new(size, 50);
        t.resize(size, (10, 20));
        let mut film = Self { t, start: Instant::now() };
        film.send("a=T,i=1,s=1,v=1,C=1", &[1, 0, 0, 255]);
        (2..=frames).for_each(|n| film.add(n, ""));
        film
    }

    fn add(&mut self, number: u8, keys: &str) {
        assert_eq!(self.send(&format!("a=f,i=1,s=1,v=1{keys}"), &[number, 0, 0, 255]), format!("\x1b_Gi=1,r={number};OK\x1b\\"));
    }

    fn send(&mut self, keys: &str, data: &[u8]) -> String {
        self.t.advance(format!("\x1b_G{keys};{}\x1b\\", STANDARD.encode(data)).as_bytes());
        String::from_utf8(self.t.take_replies()).unwrap()
    }

    /// The frame on show so many milliseconds after the start, and when the next is due.
    fn at(&mut self, time: u64) -> (u8, Option<u64>) {
        let first = self.t.grid().number(0);
        let next = self.t.play(first..first + 5, self.start + Duration::from_millis(time));
        let frame = self.t.graphics().image(1).unwrap().frame().pixels[0];
        (frame, next.map(|n| (n - self.start).as_millis() as u64))
    }
}

#[test]
fn a_film_runs_at_its_own_pace_and_loops() {
    let mut film = Film::new(3);
    film.send("a=a,i=1,s=3", &[]);
    // The first frame has no time of its own, so it is left at once and is not seen again.
    assert_eq!(film.at(0), (2, Some(40)));
    assert_eq!(film.at(39), (2, Some(43)));
    assert_eq!(film.at(40), (3, Some(80)));
    assert_eq!(film.at(80), (2, Some(120)));
    // Somebody who comes late sees the frame of that time.
    assert_eq!(film.at(170), (2, Some(200)));
}

#[test]
fn gaps_come_with_a_frame_or_later_and_can_be_none() {
    let mut film = Film::new(1);
    film.add(2, ",z=100");
    film.add(3, ",z=-1");
    film.add(4, ",z=7");
    film.add(5, ",z=0");
    film.send("a=a,i=1,s=3,r=1,z=30", &[]);
    assert_eq!([0, 30, 130, 137, 177].map(|t| film.at(t)), [(1, Some(30)), (2, Some(130)), (4, Some(137)), (5, Some(177)), (1, Some(207))]);
    // Editing one with a gap sets that as well.
    film.send("a=f,i=1,r=1,s=1,v=1,z=5", &[1, 0, 0, 255]);
    assert_eq!(film.at(177), (1, Some(182)));
}

#[test]
fn nothing_is_due_while_no_film_runs() {
    let mut film = Film::new(1);
    film.send("a=a,i=1,s=3", &[]);
    assert_eq!(film.at(0), (1, None));
    let mut film = Film::new(3);
    assert_eq!(film.at(0), (1, None));
    film.send("a=a,i=1,s=3", &[]);
    assert!(film.at(0).1.is_some());
    film.send("a=a,i=1,s=1", &[]);
    assert_eq!(film.at(1000), (2, None));
    assert!(!film.t.graphics().is_moving());
    // Nor if no frame shows for any time.
    film.send("a=a,i=1,r=2,z=-1", &[]);
    film.send("a=a,i=1,r=3,z=-1,s=3", &[]);
    assert_eq!(film.at(2000), (2, None));
}

#[test]
fn a_film_out_of_sight_neither_moves_nor_wakes() {
    let mut film = Film::new(3);
    film.send("a=a,i=1,s=3", &[]);
    assert_eq!(film.at(0), (2, Some(40)));
    film.t.advance(b"\x1b[5;1H\n\n\n");
    assert_eq!(film.at(100), (2, None));
    // It goes on where it was once it is seen again.
    let now = film.start + Duration::from_secs(60);
    assert_eq!(film.t.play(0..5, now), Some(now + Duration::from_millis(40)));
    assert_eq!(film.t.graphics().image(1).unwrap().frame().pixels[0], 3);
    film.send("a=d", &[]);
    film.send("a=p,i=1", &[]);
    film.send("a=d,d=i,i=1", &[]);
    assert_eq!(film.at(61_000).1, None);
}

#[test]
fn loops_are_counted_and_end_at_the_last_frame() {
    let mut film = Film::new(3);
    film.send("a=a,i=1,s=3,v=3", &[]);
    let seen: Vec<_> = (0..8).map(|n| film.at(n * 40)).collect();
    assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [2, 3, 2, 3, 3, 3, 3, 3]);
    assert_eq!(seen[7].1, None);
    // Zero changes nothing, and one is for ever.
    film.send("a=a,i=1,v=0", &[]);
    assert_eq!(film.at(400), (3, None));
    film.send("a=a,i=1,s=3,v=1", &[]);
    assert!((11..40).all(|n| film.at(n * 40).1.is_some()));
}

#[test]
fn one_that_is_still_coming_waits_at_its_end() {
    let mut film = Film::new(2);
    film.send("a=a,i=1,s=2", &[]);
    assert_eq!(film.at(0), (2, Some(40)));
    assert_eq!(film.at(40), (2, None));
    assert_eq!(film.at(5000), (2, None));
    film.add(3, "");
    film.add(4, "");
    // Those that come after a pause are all shown.
    assert_eq!(film.at(5010), (3, Some(5050)));
    assert_eq!(film.at(5050), (4, Some(5090)));
}

#[test]
fn the_current_frame_is_chosen_and_wrong_numbers_change_nothing() {
    let mut film = Film::new(3);
    assert_eq!(film.send("a=a,i=1,c=3", &[]), "");
    assert_eq!(film.at(0).0, 3);
    assert_eq!(film.send("a=a,i=1,c=9,r=9,z=5", &[]), "");
    assert_eq!(film.at(0).0, 3);
    assert!(film.send("a=a,i=2,c=1", &[]).contains("ENOENT"));
}

#[test]
fn frames_are_deleted_and_the_last_one_only_with_its_picture() {
    let mut film = Film::new(4);
    film.send("a=a,i=1,c=3", &[]);
    film.send("a=d,d=f,i=1,r=2", &[]);
    assert_eq!(film.at(0).0, 3);
    film.send("a=d,d=f,i=1", &[]);
    assert_eq!(film.at(0).0, 3);
    film.send("a=d,d=f,i=1,r=99", &[]);
    assert_eq!(film.at(0).0, 3);
    film.send("a=d,d=f,i=1", &[]);
    assert_eq!(film.at(0).0, 3);
    film.send("a=d,d=F,i=1", &[]);
    assert!(film.t.graphics().image(1).is_none());
}

#[test]
fn sending_a_picture_again_makes_it_still() {
    let mut film = Film::new(3);
    film.send("a=a,i=1,s=3", &[]);
    film.send("a=T,i=1,s=1,v=1,C=1", &[1, 0, 0, 255]);
    film.add(2, "");
    assert_eq!(film.at(0), (1, None));
}

/// A picture of two by one pixels with a second frame, which these keys and pixels made.
fn second(keys: &str, data: &[u8]) -> Vec<u8> {
    let mut film = Film::new(0);
    film.send("a=T,i=1,s=2,v=1,C=1", &[10, 20, 30, 255, 40, 50, 60, 255]);
    assert_eq!(film.send(&format!("a=f,i=1,{keys}"), data), "\x1b_Gi=1,r=2;OK\x1b\\");
    film.send("a=a,i=1,c=2", &[]);
    film.t.graphics().image(1).unwrap().frame().pixels.to_vec()
}

#[test]
fn a_new_frame_starts_clear_from_a_colour_or_from_another() {
    let pixel = [1, 2, 3, 255];
    assert_eq!(second("x=1,s=1,v=1", &pixel), [0, 0, 0, 0, 1, 2, 3, 255]);
    assert_eq!(second("s=1,v=1,Y=168496141", &pixel), [1, 2, 3, 255, 10, 11, 12, 13]);
    assert_eq!(second("s=1,v=1,c=1", &pixel), [1, 2, 3, 255, 40, 50, 60, 255]);
}

#[test]
fn pixels_blend_with_what_is_there_unless_they_replace_it() {
    let half = [110, 120, 130, 128];
    assert_eq!(second("s=1,v=1,c=1,X=1", &half)[..4], half);
    let blended = second("s=1,v=1,c=1", &half);
    assert!([60u8, 70, 80, 255].iter().zip(&blended).all(|(a, b)| a.abs_diff(*b) <= 1), "{blended:?}");
    // Without a word on size a copy takes the whole picture.
    let mut film = Film::new(0);
    film.send("a=T,i=1,s=2,v=1,C=1", &[10, 20, 30, 255, 40, 50, 60, 255]);
    film.send("a=f,i=1,s=2,v=1", &[0, 0, 0, 0, 110, 120, 130, 128]);
    let mut copy = |keys: &str| {
        film.send(&format!("a=c,i=1,{keys}"), &[]);
        film.t.graphics().image(1).unwrap().frame().pixels.to_vec()
    };
    let blended = copy("r=2,c=1");
    assert_eq!(blended[..4], [10, 20, 30, 255]);
    assert!([75u8, 85, 95, 255].iter().zip(&blended[4..]).all(|(a, b)| a.abs_diff(*b) <= 1), "{blended:?}");
    assert_eq!(copy("r=2,c=1,w=1,X=1,C=1")[..4], half);
    assert_eq!(copy("r=2,c=1,C=1"), [0, 0, 0, 0, 110, 120, 130, 128]);
}

#[test]
fn a_frame_may_come_in_parts() {
    let mut film = Film::new(1);
    let mut part = |keys: &str, data: &[u8]| film.send(keys, data);
    assert_eq!(part("a=f,i=1,s=1,v=1,m=1", &[1, 2, 3]) + &part("a=f,m=1", &[]) + &part("a=f,m=0", &[255]), "\x1b_Gi=1,r=2;OK\x1b\\");
}
