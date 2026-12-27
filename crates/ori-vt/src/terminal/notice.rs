//! What programs want announced: OSC 9, OSC 777 and kitty's OSC 99, which comes in pieces.

use super::base64::BASE64;
use super::event::weight_of;
use super::words::Pairs;
use base64::Engine;
use std::collections::VecDeque;
use std::sync::Arc;

/// Text that programs may have shown outside of the terminal.
const MAX_TEXT: usize = 4 << 10;
/// Pieces of so many at a time; whoever begins more loses the oldest.
const MOST: usize = 8;
const MAX_NAME: usize = 128;
const MOST_BUTTONS: usize = 4;
/// The file of an icon, and how many of those are kept that a program wants to use again.
const MAX_ICON: usize = 128 << 10;
const MOST_ICONS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Occasion {
    #[default]
    Always,
    /// The pane has not the keyboard.
    Unfocused,
    /// The pane cannot be seen either.
    Invisible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Urgency {
    Low,
    #[default]
    Normal,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    /// By which the program means it later. Safe to send back.
    pub id: Option<String>,
    pub title: String,
    pub body: String,
    /// The program, as it calls itself, and what kind of news this is.
    pub app: String,
    pub kinds: Vec<String>,
    /// Names of icons, the best first, and those of the program itself.
    pub icons: Vec<String>,
    pub badges: Vec<String>,
    /// The file of one, as the program sent it.
    pub picture: Option<Arc<[u8]>>,
    pub sound: String,
    pub buttons: Vec<String>,
    pub urgency: Urgency,
    pub occasion: Occasion,
    /// What a click does: leads to the pane, and tells the program.
    pub leads: bool,
    pub reports: bool,
    /// The program wants to know when it is gone.
    pub reports_end: bool,
    /// Milliseconds it stays; none is up to the system, and zero is for good.
    pub stays: Option<u32>,
}

impl Default for Notice {
    fn default() -> Self {
        Self {
            id: None,
            title: String::new(),
            body: String::new(),
            app: String::new(),
            kinds: Vec::new(),
            icons: Vec::new(),
            badges: Vec::new(),
            picture: None,
            sound: String::new(),
            buttons: Vec::new(),
            urgency: Urgency::default(),
            occasion: Occasion::default(),
            leads: true,
            reports: false,
            reports_end: false,
            stays: None,
        }
    }
}

impl Notice {
    pub fn new(title: &str, body: &str) -> Self {
        Self { title: plain(title, MAX_TEXT), body: plain(body, MAX_TEXT), ..Self::default() }
    }

    pub(super) fn weight(&self) -> usize {
        let Self { id, title, body, app, kinds, icons, badges, picture, sound, buttons, urgency: _, occasion: _, leads: _, reports: _, reports_end: _, stays: _ } = self;
        let texts = [title, body, app, sound].map(String::len).iter().sum::<usize>() + id.as_ref().map_or(0, String::len);
        size_of::<Self>() + texts + [kinds, icons, badges, buttons].map(|names| weight_of(names)).iter().sum::<usize>() + picture.as_ref().map_or(0, |p| p.len())
    }

    /// What tells the program of a click, on a button if one is named.
    pub fn clicked(&self, button: Option<usize>) -> String {
        format!("\x1b]99;i={};{}\x1b\\", self.name(), button.map_or(String::new(), |b| b.to_string()))
    }

    /// What tells the program that it is gone.
    pub fn ended(&self) -> String {
        format!("\x1b]99;i={}:p=close;\x1b\\", self.name())
    }

    fn name(&self) -> &str {
        self.id.as_deref().unwrap_or("0")
    }
}

/// What came of a piece.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Piece {
    Whole(Box<Notice>),
    Close(String),
    Alive(String),
    Answer(String),
    Nothing,
}

/// Those of which not every piece has come. Text that is encoded is kept so, as a piece may
/// end within a character of it.
#[derive(Default)]
pub(super) struct Pieces {
    waiting: VecDeque<Part>,
    /// By the names that the program gave them, the latest last.
    icons: VecDeque<(String, Arc<[u8]>)>,
}

#[derive(Default)]
struct Part {
    notice: Notice,
    title: Vec<u8>,
    body: Vec<u8>,
    buttons: Vec<u8>,
    picture: Vec<u8>,
    /// The name by which its icon is known or will be.
    known: Option<String>,
}

/// Without controls, which could reach a shell or a title.
fn plain(text: &str, most: usize) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control() || *c == '\n').collect();
    out.truncate(out.floor_char_boundary(most));
    out
}

/// It goes back to the program, whose shell might read it.
fn identifier(text: &str) -> Option<String> {
    let name: String = text.chars().filter(|c| c.is_ascii_alphanumeric() || "_-+.".contains(*c)).take(MAX_NAME).collect();
    (!name.is_empty()).then_some(name)
}

/// What can be asked for, as programs find out by asking.
const ABLE: &str = "a=focus,report:c=1:o=always,unfocused,invisible:p=title,body,close,alive,buttons,icon,?:s=system,silent,error,warn,warning,info,question:N=1:u=0,1,2:w=1";

impl Pieces {
    /// Reads what follows `99;`.
    pub(super) fn take(&mut self, rest: &str) -> Piece {
        let Some((keys, payload)) = rest.split_once(';') else { return Piece::Nothing };
        let pairs = || Pairs::new(keys, ':').iter().map(|(key, value)| (key.trim_start(), value.trim_end()));
        let last = |key: &str| pairs().filter(|p| p.0 == key).last().map(|p| p.1);
        let id = last("i").and_then(identifier);
        let kind = last("p").unwrap_or("title");
        match (kind, &id) {
            ("?", _) => return Piece::Answer(format!("\x1b]99;i={}:p=?;{ABLE}\x1b\\", id.as_deref().unwrap_or("0"))),
            ("alive", _) => return Piece::Alive(id.unwrap_or_else(|| "0".into())),
            ("close", Some(id)) => {
                self.waiting.retain(|w| w.notice.id.as_ref() != Some(id));
                return Piece::Close(id.clone());
            }
            ("close", None) => return Piece::Nothing,
            _ => {}
        }
        // Pieces without a name cannot be told apart, and each is whole.
        let known = id.as_ref().and_then(|_| self.waiting.iter().position(|w| w.notice.id == id));
        let Part { mut notice, mut title, mut body, mut buttons, mut picture, known: mut icon } = known.and_then(|at| self.waiting.remove(at)).unwrap_or_default();
        notice.id = id;
        let word = |text: &str| BASE64.decode(text).ok().map(|b| plain(&String::from_utf8_lossy(&b), MAX_NAME)).filter(|w| !w.is_empty());
        for (key, value) in pairs() {
            match key {
                "a" => {
                    for action in value.split(',') {
                        let (on, action) = action.strip_prefix('-').map_or((true, action), |a| (false, a));
                        match action {
                            "focus" => notice.leads = on,
                            "report" => notice.reports = on,
                            _ => {}
                        }
                    }
                }
                "c" => notice.reports_end = value != "0",
                "f" => notice.app = word(value).unwrap_or_default(),
                "t" if notice.kinds.len() < MOST => notice.kinds.extend(word(value)),
                "n" if notice.icons.len() < MOST => notice.icons.extend(word(value)),
                "N" if notice.badges.len() < MOST => notice.badges.extend(word(value)),
                "g" => icon = identifier(value),
                "s" => notice.sound = word(value).unwrap_or_default(),
                "u" => {
                    notice.urgency = match value {
                        "0" => Urgency::Low,
                        "2" => Urgency::Critical,
                        _ => Urgency::Normal,
                    }
                }
                "o" => {
                    notice.occasion = match value {
                        "unfocused" => Occasion::Unfocused,
                        "invisible" => Occasion::Invisible,
                        _ => Occasion::Always,
                    }
                }
                "w" => notice.stays = value.parse().ok(),
                _ => {}
            }
        }
        let bytes = if last("e").is_some_and(|e| e != "0") { BASE64.decode(payload).unwrap_or_default() } else { payload.into() };
        let (part, most) = match kind {
            "title" => (&mut title, MAX_TEXT),
            "body" => (&mut body, MAX_TEXT),
            "buttons" => (&mut buttons, MAX_TEXT),
            // One byte more shows that it is cut.
            "icon" => (&mut picture, MAX_ICON + 1),
            _ => (&mut Vec::new(), 0),
        };
        part.extend(bytes.iter().take(most.saturating_sub(part.len())));
        if last("d") == Some("0") && notice.id.is_some() {
            if self.waiting.len() == MOST {
                self.waiting.pop_front();
            }
            self.waiting.push_back(Part { notice, title, body, buttons, picture, known: icon });
            return Piece::Nothing;
        }
        let text = |bytes: &[u8]| plain(&String::from_utf8_lossy(bytes), MAX_TEXT);
        (notice.title, notice.body) = (text(&title), text(&body));
        notice.buttons = text(&buttons).split('\u{2028}').filter(|b| !b.is_empty()).take(MOST_BUTTONS).map(|b| plain(b, MAX_NAME)).collect();
        notice.picture = self.icon(icon, picture);
        if notice.title.is_empty() {
            notice.title = std::mem::take(&mut notice.body);
        }
        if notice.title.is_empty() { Piece::Nothing } else { Piece::Whole(Box::new(notice)) }
    }

    /// The file that came with a notice, or that which came before under its name.
    fn icon(&mut self, name: Option<String>, file: Vec<u8>) -> Option<Arc<[u8]>> {
        let file: Option<Arc<[u8]>> = Some(file).filter(|f| (1..=MAX_ICON).contains(&f.len())).map(Into::into);
        let Some(name) = name else { return file };
        let kept = self.icons.iter().position(|i| i.0 == name).and_then(|at| self.icons.remove(at));
        let file = file.or(kept.map(|k| k.1))?;
        if self.icons.len() == MOST_ICONS {
            self.icons.pop_front();
        }
        self.icons.push_back((name, file.clone()));
        Some(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(pieces: &[&str]) -> Notice {
        let mut all = Pieces::default();
        let (last, first) = pieces.split_last().unwrap();
        first.iter().for_each(|p| assert_eq!(all.take(p), Piece::Nothing, "{p}"));
        match all.take(last) {
            Piece::Whole(notice) => *notice,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_notice_is_put_together_from_its_pieces() {
        assert_eq!(whole(&[";Hello world"]), Notice::new("Hello world", ""));
        let named = |title: &str, body: &str| Notice { id: Some("1".into()), ..Notice::new(title, body) };
        assert_eq!(whole(&["i=1:d=0;Hello ", "i=1:d=0:p=title;world", "i=1:p=body;This; is"]), named("Hello world", "This; is"));
        // Two at once, and one whose encoded text is cut within a character.
        let mut all = Pieces::default();
        all.take("i=1:d=0:e=1;w6Q=");
        all.take("i=2:d=0;two");
        all.take("i=1:d=0:e=1:p=body;ww==");
        assert_eq!(all.take("i=1:e=1:p=body;pA=="), Piece::Whole(Box::new(named("ä", "ä"))));
        assert_eq!(all.take("i=2:p=body;x"), Piece::Whole(Box::new(Notice { id: Some("2".into()), ..Notice::new("two", "x") })));
        // News without a title has its text as one, and none at all is no news.
        assert_eq!(whole(&["p=body;only"]).title, "only");
        assert_eq!((all.take(";"), all.take("no payload"), all.take("p=body;")), (Piece::Nothing, Piece::Nothing, Piece::Nothing));
    }

    #[test]
    fn all_that_a_program_may_say_of_it_is_read() {
        let n = whole(&["i=x:a=report,-focus:c=1:f=Zm9v:t=YQ==:t=Yg==:n=aW5mbw==:s=c2lsZW50:u=2:o=invisible:w=1500:d=0;T", "i=x:p=buttons;Yes\u{2028}No\u{2028}"]);
        assert_eq!((n.app.as_str(), n.kinds.as_slice(), n.icons[0].as_str(), n.sound.as_str()), ("foo", ["a".to_string(), "b".into()].as_slice(), "info", "silent"));
        assert_eq!((n.urgency, n.occasion, n.stays, n.leads, n.reports, n.reports_end), (Urgency::Critical, Occasion::Invisible, Some(1500), false, true, true));
        assert_eq!(n.buttons, ["Yes", "No"]);
        assert_eq!((n.clicked(None), n.clicked(Some(2)), n.ended()), ("\x1b]99;i=x;\x1b\\".into(), "\x1b]99;i=x;2\x1b\\".into(), "\x1b]99;i=x:p=close;\x1b\\".into()));
        assert_eq!(whole(&["w=-1;x"]).stays, None);
        assert_eq!(whole(&[";x"]).clicked(None), "\x1b]99;i=0;\x1b\\");
    }

    #[test]
    fn an_icon_comes_in_pieces_and_is_known_by_its_name_later() {
        let mut all = Pieces::default();
        assert_eq!(all.take("i=1:d=0:p=icon:e=1:g=one;AAE="), Piece::Nothing);
        assert_eq!(all.take("i=1:d=0:p=icon:e=1;Ag=="), Piece::Nothing);
        let mut picture = |piece: &str| if let Piece::Whole(n) = all.take(piece) { n.picture.map(|p| p.to_vec()) } else { panic!("no notice") };
        assert_eq!(picture("i=1;news"), Some(vec![0, 1, 2]));
        assert_eq!((picture("g=one;again"), picture("g=two;other"), picture(";none")), (Some(vec![0, 1, 2]), None, None));
        // One that is sent by itself is no news, but known, and pushes the oldest out.
        for name in ["a", "b", "c", "d"] {
            assert_eq!(all.take(&format!("p=icon:e=1:g={name};AAE=")), Piece::Nothing);
        }
        assert_eq!((all.icons.len(), &*all.icons[0].0), (MOST_ICONS, "a"));
        // A cut picture is none.
        let much = format!("i=2:d=0:p=icon;{}", "x".repeat(3000));
        (0..100).for_each(|_| assert_eq!(all.take(&much), Piece::Nothing));
        assert_eq!(all.waiting[0].picture.len(), MAX_ICON + 1);
        assert!(matches!(all.take("i=2;x"), Piece::Whole(n) if n.picture.is_none()));
        assert_eq!(whole(&["N=Zm9v:n=YmFy;x"]).badges, ["foo"]);
    }

    /// Each word of the answer to a question does what no unknown word does.
    #[test]
    fn what_is_said_to_be_there_is() {
        let usual = whole(&["i=1;x"]);
        for (key, words) in ABLE.split(':').map(|f| f.split_once('=').unwrap()) {
            for word in words.split(',') {
                match key {
                    "p" => {
                        let told = |kind: &str| {
                            let mut all = Pieces::default();
                            let first = all.take(&format!("i=1:d=0:p={kind};x"));
                            (first, format!("{:?}", all.take("i=1;y")))
                        };
                        assert_ne!(told(word), told("unknown"), "{word}");
                    }
                    // Whoever plays it knows the names.
                    "s" => assert_eq!(whole(&[&format!("s={};x", BASE64.encode(word))]).sound, word),
                    // A program is known by these from the start, and they can be taken away.
                    "a" => assert_ne!(whole(&[&format!("i=1:a={word};x")]), whole(&[&format!("i=1:a=-{word};x")]), "{word}"),
                    "N" => assert_eq!(whole(&["N=Zm9v;x"]).badges, ["foo"]),
                    _ if matches!((key, word), ("o", "always") | ("u", "1")) => assert_eq!(whole(&[&format!("i=1:{key}={word};x")]), usual),
                    _ => assert_ne!(whole(&[&format!("i=1:{key}={word};x")]), usual, "{key}={word}"),
                }
            }
        }
    }

    #[test]
    fn nothing_of_it_reaches_a_shell_or_grows_without_bound() {
        let mut all = Pieces::default();
        let Piece::Answer(answer) = all.take("i=a$(id)`\r\n:p=?;") else { panic!("no answer") };
        assert_eq!(answer, "\x1b]99;i=aid:p=?;".to_string() + ABLE + "\x1b\\");
        let long = format!("i=1:d=0;{}", "x".repeat(3000));
        (0..100).for_each(|_| assert_eq!(all.take(&long), Piece::Nothing));
        (0..100).for_each(|n| assert_eq!(all.take(&format!("i=n{n}:d=0;x")), Piece::Nothing));
        assert_eq!(all.waiting.len(), MOST);
        let Piece::Whole(n) = all.take("e=1;GxtdMDt4Bw==") else { panic!("no notice") };
        assert_eq!(n.title, "]0;x");
        assert!(whole(&[&format!(";{}", "ä".repeat(5000))]).title.len() <= MAX_TEXT);
    }

    #[test]
    fn one_can_be_closed_and_asked_after() {
        let mut all = Pieces::default();
        all.take("i=1:d=0;half");
        assert_eq!(all.take("i=1:p=close;"), Piece::Close("1".into()));
        assert!(all.waiting.is_empty());
        assert_eq!((all.take("p=close;"), all.take("i=q:p=alive;")), (Piece::Nothing, Piece::Alive("q".into())));
    }
}
