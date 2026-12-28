//! What tabs are called where the person wrote a format for it: which of the formats counts, and
//! what is put into it. A name that was typed for a tab comes before all of this, and without a
//! format nothing here is asked.

pub mod acts;

use crate::percent;
use crate::system;
use ori_mux::title::{Fact, Form, Format, Formats, Known, LETTERS, MAX_FORMAT, Ssh};
use ori_mux::{ContentId, Tab, TabId, Window};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{LazyLock, OnceLock};
use std::time::Instant;

/// The formats of each profile that has any, and of the panes without a profile.
pub type ProfileFormats = BTreeMap<Option<String>, Formats>;

/// What people are told of each letter, by its id, in the order of `LETTERS`.
pub const ABOUT: [(&str, &str); LETTERS.len()] = [
    ("program", "Running program or shell"),
    ("folder", "Current folder (name only)"),
    ("path", "Current folder (full)"),
    ("title", "Title set by the program"),
    ("number", "Tab number (starting at 1)"),
    ("user", "User name"),
    ("user_at", "User name with @ (if known)"),
    ("machine", "Host name (short)"),
    ("machine_and_port", "Host name (full, with custom port)"),
    ("command", "Command run over SSH (may show secrets)"),
    ("prompt", "Prompt symbol ($, or # as admin)"),
    ("profile", "Profile name"),
    ("percent", "Percent sign"),
];

/// The program in front of a pane, as it was found at the last look.
#[derive(Clone, PartialEq, Eq)]
pub struct Front {
    pub program: String,
    /// Where it goes, if it is ssh.
    pub ssh: Option<Ssh>,
}

impl Front {
    /// Keeps nothing of the arguments but what ssh says with them, since they can hold secrets.
    pub fn of(program: String, arguments: Option<&[String]>) -> Self {
        let ssh = (program == "ssh").then(|| Ssh::read(arguments.unwrap_or_default()));
        Self { program, ssh }
    }
}

/// A folder on another machine, as the shell there reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct There {
    pub machine: String,
    pub directory: String,
}

impl There {
    /// Reads `file://machine/folder`. None if it names no machine, or one that is this one.
    pub fn read(reported: &str, is_here: impl Fn(&str) -> bool) -> Option<Self> {
        let rest = reported.strip_prefix("file://")?;
        let (machine, path) = rest.split_at(rest.find('/')?);
        if machine.is_empty() || machine.eq_ignore_ascii_case("localhost") || is_here(machine) {
            return None;
        }
        let path = String::from_utf8_lossy(&percent::decoded(path)).into_owned();
        // A drive of Windows follows the slash.
        let drive = path.strip_prefix('/').filter(|p| p.as_bytes().get(1) == Some(&b':') && p.as_bytes()[0].is_ascii_alphabetic());
        Some(Self { machine: machine.into(), directory: drive.map_or(path.clone(), String::from) })
    }
}

/// Some machines give their whole name, and some only its first part.
fn is_same_machine(a: &str, b: &str) -> bool {
    let first = |name: &str| name.split('.').next().unwrap_or_default().to_ascii_lowercase();
    a.eq_ignore_ascii_case(b) || first(a) == first(b) && !(a.contains('.') && b.contains('.'))
}

/// What was found in front of a pane and what was reported there, each with its time, so that a
/// report from an earlier connection is told from one of this.
#[derive(Clone, Default)]
pub struct Way {
    front: Option<Front>,
    /// The last look at which something else led to where the pane is now, or nothing did.
    other: Option<Instant>,
    looked: Option<Instant>,
    there: Option<(There, Instant)>,
}

impl Way {
    /// Takes in what a look found that began at this time. In a pane that the app itself runs on
    /// another machine only ssh leads on from there, so an editor leaves the folder as it is.
    pub fn found(&mut self, front: Option<Front>, is_hosted: bool, at: Instant) {
        let leads = |front: &Option<Front>| front.clone().filter(|f| !is_hosted || f.ssh.is_some());
        if self.looked.is_some() && leads(&self.front) != leads(&front) {
            // It can have reported before the first look that saw it, but not before this one.
            self.other = self.looked;
        }
        (self.front, self.looked) = (front, Some(at));
    }

    /// Takes in what a shell reported, or None if that was a folder on this machine.
    pub fn reported(&mut self, there: Option<There>, at: Instant) {
        self.there = there.map(|t| (t, at));
    }

    pub fn front(&self) -> Option<&Front> {
        self.front.as_ref()
    }

    /// What was reported since the pane is where it is now.
    pub fn there(&self) -> Option<&There> {
        self.there.as_ref().filter(|(_, at)| self.other.is_none_or(|other| *at > other)).map(|(there, _)| there)
    }
}

/// What the app knows of itself, which is asked once.
#[derive(Debug, Clone, Default)]
pub struct Here {
    pub user: Option<String>,
    pub machine: Option<String>,
    pub home: Option<String>,
    pub superuser: Option<bool>,
}

impl Here {
    pub fn own() -> &'static Self {
        static OWN: OnceLock<Here> = OnceLock::new();
        OWN.get_or_init(|| Self {
            user: ["USER", "LOGNAME", "USERNAME"].iter().find_map(|name| std::env::var(name).ok().filter(|user| !user.is_empty())),
            machine: ori_pty::host(),
            home: system::home().map(|home| home.to_string_lossy().into_owned()),
            superuser: Some(is_superuser()),
        })
    }
}

#[cfg(unix)]
fn is_superuser() -> bool {
    rustix::process::geteuid().is_root()
}

#[cfg(windows)]
fn is_superuser() -> bool {
    // SAFETY: it takes nothing and only looks at the rights of this process.
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// What is known of the pane that a tab is called after.
#[derive(Clone, Default)]
pub struct Pane<'a> {
    /// The machine that the app itself runs it on, as it is given to ssh.
    pub host: Option<&'a str>,
    /// What it was started with, which is in front while nothing else is. Empty if nobody knows.
    pub shell: &'a str,
    pub front: Option<&'a Front>,
    /// What was reported since the program in front came there, by [`Way::there`].
    pub there: Option<&'a There>,
    /// Its folder on this machine.
    pub directory: Option<Cow<'a, str>>,
    /// What the program itself wants as title.
    pub title: &'a str,
    pub profile: Option<&'a str>,
    /// The title goes where others read it too, so the command that ssh runs is left out: it can
    /// hold a secret.
    pub is_told: bool,
}

impl Pane<'_> {
    /// Whether the person works on another machine there. What a shell reported says so only while
    /// something is in front: the one that waits is on this machine, and many never report that
    /// they are back.
    pub fn form(&self) -> Form {
        let is_away = self.host.is_some() || self.front.is_some_and(|f| f.ssh.is_some() || self.there.is_some());
        if is_away { Form::Remote } else { Form::Local }
    }
}

/// What a tab is called by its formats and those of the settings. None if it has none, or if there
/// is nothing to show, and then it is called as without. A tab that is folded away has no number.
pub fn title(own: &Formats, usual: &Formats, pane: &Pane, here: &Here, number: Option<usize>) -> Option<String> {
    let form = pane.form();
    let format = own.chosen(usual, form)?;
    let program = pane.front.map_or(pane.shell, |f| &f.program);
    let known = Known { program: Some(program), title: Some(pane.title), number, profile: pane.profile, ..Known::default() };
    if form == Form::Local {
        return format.fill(&Known {
            directory: pane.directory.as_deref(),
            home: here.home.as_deref(),
            user: here.user.as_deref(),
            machine: here.machine.as_deref(),
            superuser: here.superuser,
            ..known
        });
    }
    let host = pane.host.map(|h| Ssh::read(&["--", h]));
    let ssh = host.as_ref().or(pane.front.and_then(|f| f.ssh.as_ref()));
    // From the machine that was typed one can have gone on to another, which only its shell tells.
    // Who one is there, and by which port, is not known then.
    let typed = ssh.and_then(|s| s.machine.as_deref());
    let there = pane.there.map(|t| t.machine.as_str());
    let ssh = ssh.filter(|_| typed.zip(there).is_none_or(|(typed, there)| is_same_machine(typed, there)));
    let machine = there.or(typed);
    format.fill(&Known {
        directory: pane.there.map(|t| t.directory.as_str()),
        user: ssh.and_then(|s| s.user.as_deref()),
        machine,
        port: ssh.and_then(|s| s.port),
        command: ssh.and_then(|s| s.command.as_deref()).filter(|_| !pane.is_told),
        ..known
    })
}

/// The formats of the settings for a profile.
pub fn usual<'a>(all: &'a ProfileFormats, profile: Option<&str>) -> &'a Formats {
    static NONE: LazyLock<Formats> = LazyLock::new(Formats::default);
    // Mostly nothing is set, and then nothing is looked for.
    if all.is_empty() { &NONE } else { all.get(&profile.map(String::from)).unwrap_or(&NONE) }
}

/// Whether the person typed a name for the tab, which no format changes.
fn is_named(tab: &Tab) -> bool {
    tab.named().is_some_and(|name| !name.is_auto())
}

/// Whether a format says what the tab is called.
pub fn is_formatted(tab: &Tab, all: &ProfileFormats, profile: Option<&str>) -> bool {
    !(is_named(tab) || tab.formats().is_empty() && usual(all, profile).is_empty())
}

/// Whether the system has to be asked what is in front of a pane for the title of its tab.
pub fn is_asked(tab: &Tab, all: &ProfileFormats, profile: Option<&str>) -> bool {
    is_formatted(tab, all, profile) && asks(tab.formats(), usual(all, profile))
}

/// Whether a folder can be in its title.
pub fn shows_folder(tab: &Tab, all: &ProfileFormats, profile: Option<&str>) -> bool {
    tab.formats().chosen(usual(all, profile), Form::Local).is_some_and(|f| f.needs(Fact::Directory))
}

/// What a tab is called if a format says so. `pane` is asked only then for what the tab goes by.
pub fn called<'a>(window: &Window, tab: &Tab, all: &ProfileFormats, pane: impl FnOnce(ContentId) -> Option<Pane<'a>>) -> Option<String> {
    if tab.formats().is_empty() && all.is_empty() || is_named(tab) {
        return None;
    }
    let pane = pane(tab.current()?.content)?;
    // As the keys count: what is folded away has no place.
    let number = window.shown().position(|t| t.id() == tab.id()).map(|at| at + 1);
    title(tab.formats(), usual(all, pane.profile), &pane, Here::own(), number)
}

/// Where a tab is called by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Where {
    /// In the bar, and to a screen reader that reads the bar. Only here is there little room.
    Bar,
    /// Over its picture.
    Preview,
    /// In a list, whose rows scripts can ask for. People search there by words that a short name
    /// leaves out.
    List,
    /// In the title of its window, which the desktop and other programs read.
    Desktop,
}

/// Panes that tabs are called after. What else they are is not needed here.
pub trait Panes {
    fn known(&self, content: ContentId) -> Option<Pane<'_>>;
    /// The title that the program gives itself, or the short one it has for a tab.
    fn said(&self, content: ContentId, is_whole: bool) -> Option<&str>;
}

/// What the names of tabs are made of. Every place that shows one asks here, so that a tab is
/// found again by the name that it has in the bar.
#[derive(Clone, Copy)]
pub struct Names<'a> {
    pub consoles: &'a dyn Panes,
    /// Those of last time that have no shell yet.
    pub asleep: &'a dyn Panes,
    pub formats: &'a ProfileFormats,
}

impl<'a> Names<'a> {
    /// The name that was typed, else what a format makes, else a name that was found for the tab,
    /// and else what its program says.
    pub fn of(&self, window: &Window, tab: &Tab, place: Where) -> String {
        let is_told = matches!(place, Where::List | Where::Desktop);
        let given = self.formatted(window, tab, is_told).or_else(|| tab.name().map(String::from));
        given.or_else(|| self.said(tab.current()?.content, place)).unwrap_or_default()
    }

    /// What it is called if a format says so. `is_told` is for what others than the person at the
    /// screen may read.
    pub fn formatted(&self, window: &Window, tab: &Tab, is_told: bool) -> Option<String> {
        called(window, tab, self.formats, |content| self.known(content, is_told))
    }

    fn known(&self, content: ContentId, is_told: bool) -> Option<Pane<'a>> {
        let known = self.consoles.known(content).or_else(|| self.asleep.known(content));
        known.map(|pane| Pane { is_told, ..pane })
    }

    /// What the program of a pane says, one of last time too that has no shell yet.
    fn said(&self, content: ContentId, place: Where) -> Option<String> {
        let is_whole = place != Where::Bar;
        let title = self.consoles.said(content, is_whole).or_else(|| self.asleep.said(content, is_whole))?.to_string();
        Some(if is_whole { title } else { short(title, machine()) })
    }
}

/// What this machine calls itself, without its domain.
fn machine() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(|| {
        #[cfg(unix)]
        let name = {
            let mut name = [0u8; 256];
            // SAFETY: it writes at most as many bytes as it is told, and the last stays 0.
            unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
            String::from_utf8_lossy(name.split(|b| *b == 0).next().unwrap_or_default()).into_owned()
        };
        #[cfg(windows)]
        let name = std::env::var("COMPUTERNAME").unwrap_or_default();
        name.split('.').next().unwrap_or_default().to_string()
    })
}

/// Many shells call themselves by who is where and then the folder, of which a tab has room
/// for the first only. That is the same in all panes, unless they are on other machines.
fn short(title: String, machine: &str) -> String {
    let rest = title.split_once(':').and_then(|(who, place)| {
        let (user, host) = who.split_once('@')?;
        let own = !user.contains(' ') && !machine.is_empty() && host.split('.').next()?.eq_ignore_ascii_case(machine);
        Some(place.trim_start()).filter(|p| own && !p.is_empty())
    });
    rest.map(String::from).unwrap_or(title)
}

/// A format out of a file, which may be someone else's.
pub fn from_file(text: Option<String>) -> Format {
    text.filter(|t| t.chars().count() <= MAX_FORMAT).map_or_else(Format::default, |t| Format::read(&t))
}

/// The list in which a format is written, with what was typed there for both forms.
pub struct Forming {
    pub tab: TabId,
    pub form: Form,
    /// What was in the line when the rows were made for it.
    pub text: String,
    /// The text of the other form.
    pub other: String,
}

impl Forming {
    /// Both texts, that for this machine first.
    pub fn texts(&self) -> [&str; 2] {
        if self.form == Form::Local { [&self.text, &self.other] } else { [&self.other, &self.text] }
    }

    /// Goes to the other form, and says what stands in the line there.
    pub fn turn(&mut self) -> &str {
        self.form = if self.form == Form::Local { Form::Remote } else { Form::Local };
        std::mem::swap(&mut self.text, &mut self.other);
        &self.text
    }
}

/// What a text would call a tab now, if it were its format for this form.
pub fn preview(text: &str, form: Form, pane: &Pane, number: Option<usize>) -> Option<String> {
    // What is known of this machine would be a lie about another.
    if form == Form::Remote && pane.form() == Form::Local {
        return None;
    }
    title(&Formats { local: Format::read(text), ..Formats::default() }, &Formats::default(), pane, Here::own(), number)
}

/// Whether the system has to be asked what is in front of a pane for its tab's title.
pub fn asks(own: &Formats, usual: &Formats) -> bool {
    // A form of its own for other machines counts by what is in front, whatever is in it.
    let parts = !own.remote.is_empty() || !usual.remote.is_empty();
    let facts = [Fact::Program, Fact::Directory, Fact::User, Fact::Machine, Fact::Port, Fact::Command, Fact::Superuser];
    parts || own.chosen(usual, Form::Local).is_some_and(|format| facts.into_iter().any(|f| format.needs(f)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::console::Consoles;
    use crate::console::mouse::console;
    use crate::restore::Was;
    use ori_mux::title::Format;
    use ori_mux::{Place, Session};
    use std::collections::HashMap;
    use std::time::Duration;

    fn formats(local: &str, remote: &str) -> Formats {
        Formats { local: Format::read(local), remote: Format::read(remote) }
    }

    fn here() -> Here {
        Here { user: Some("me".into()), machine: Some("desk.example.org".into()), home: Some("/home/me".into()), superuser: Some(false) }
    }

    fn front(line: &str) -> Front {
        let mut words = line.split(' ').map(String::from);
        let program = words.next().unwrap();
        Front::of(program, Some(&words.collect::<Vec<_>>()))
    }

    const PANE: Pane = Pane { host: None, shell: "bash", front: None, there: None, directory: Some(Cow::Borrowed("/home/me/ori")), title: "hello", profile: Some("Work"), is_told: false };
    const LOCAL: &str = "%d : %n";
    const REMOTE: &str = "(%u) %H";

    fn called(pane: &Pane) -> String {
        title(&formats(LOCAL, REMOTE), &Formats::default(), pane, &here(), Some(2)).unwrap_or_default()
    }

    #[test]
    fn every_letter_is_told_about() {
        assert_eq!(ABOUT.map(|(id, _)| id), LETTERS.map(|l| l.id));
    }

    #[test]
    fn a_shell_that_waits_is_named_and_so_is_what_it_runs() {
        assert_eq!(called(&PANE), "ori : bash");
        assert_eq!(called(&Pane { front: Some(&front("vim notes")), ..PANE }), "ori : vim");
        assert_eq!(called(&Pane { directory: None, ..PANE }), "bash");
        let all = |number| title(&formats("%# %u@%h %D %B %w %p", ""), &Formats::default(), &PANE, &here(), number);
        assert_eq!(all(Some(2)).as_deref(), Some("2 me@desk ~/ori $ hello Work"));
        assert_eq!(all(None).as_deref(), Some("me@desk ~/ori $ hello Work"), "one that is folded away");
    }

    #[test]
    fn work_on_another_machine_has_its_own_form() {
        let there = There { machine: "far.example.org".into(), directory: "/srv/web".into() };
        assert_eq!(called(&Pane { front: Some(&front("ssh -p 2222 ann@srv")), ..PANE }), "(ann) srv:2222");
        // The system does not always say what it was started with.
        assert_eq!(called(&Pane { front: Some(&Front::of("ssh".into(), None)), ..PANE }), "");
        // Something else that goes there, and reports.
        assert_eq!(called(&Pane { front: Some(&front("mosh-client x")), there: Some(&there), ..PANE }), "far.example.org");
        // The shell is back and has not said so.
        assert_eq!(called(&Pane { there: Some(&there), ..PANE }), "ori : bash");
        // The app is what goes there.
        let there = There { machine: "srv".into(), ..there };
        let ours = Pane { host: Some("ann@srv"), directory: None, there: Some(&there), ..PANE };
        assert_eq!(called(&ours), "(ann) srv");
        let one = |pane: &Pane| title(&formats("%u@%h %d : %n $", ""), &Formats::default(), pane, &here(), Some(1));
        assert_eq!(one(&ours).as_deref(), Some("ann@srv web : bash $"), "one form serves both");
        assert_eq!(one(&Pane { front: Some(&front("vim x")), ..ours }).as_deref(), Some("ann@srv web : vim $"));
    }

    #[test]
    fn a_report_counts_more_than_what_was_typed_if_it_is_of_this_connection() {
        let start = Instant::now();
        let at = |n: u64| start + Duration::from_secs(n);
        let there = |machine: &str| Some(There { machine: machine.into(), directory: "/srv".into() });
        let ssh = || Some(front("ssh -p 2222 ann@srv"));
        let of = |way: &Way| called(&Pane { front: way.front(), there: way.there(), ..PANE });
        let mut way = Way::default();
        way.found(None, false, at(0));
        way.found(ssh(), false, at(2));
        assert_eq!(of(&way), "(ann) srv:2222", "nothing was reported");
        way.reported(there("srv.example.org"), at(3));
        assert_eq!(of(&way), "(ann) srv.example.org:2222");
        way.found(ssh(), false, at(4));
        way.reported(there("second"), at(5));
        assert_eq!(of(&way), "second", "one went on from there, as nobody knows who");
        way.found(ssh(), false, at(6));
        assert_eq!(of(&way), "second");
        way.found(None, false, at(7));
        assert_eq!(of(&way), "ori : bash");
        way.found(ssh(), false, at(9));
        assert_eq!(of(&way), "(ann) srv:2222", "that report is of the connection before");
        // Without a look at the shell between the two.
        way.reported(there("srv"), at(10));
        way.found(ssh(), false, at(11));
        way.found(Some(front("ssh bob@other")), false, at(12));
        assert_eq!(of(&way), "(bob) other");
        // It reported before the first look that found it.
        way.found(None, false, at(13));
        way.reported(there("srv"), at(14));
        way.found(ssh(), false, at(15));
        assert_eq!(of(&way), "(ann) srv:2222");
        assert!(way.there().is_some());
        way.reported(None, at(16));
        assert!(way.there().is_none());
    }

    #[test]
    fn where_the_app_goes_itself_only_ssh_leads_on() {
        let start = Instant::now();
        let at = |n: u64| start + Duration::from_secs(n);
        let there = |machine: &str| Some(There { machine: machine.into(), directory: "/srv/web".into() });
        let of = |way: &Way| {
            let pane = Pane { host: Some("ann@srv"), directory: None, front: way.front(), there: way.there(), ..PANE };
            title(&formats("%U%h %d", ""), &Formats::default(), &pane, &here(), Some(1)).unwrap()
        };
        let mut way = Way::default();
        way.reported(there("srv"), at(0));
        way.found(None, true, at(1));
        way.found(Some(front("vim x")), true, at(2));
        assert_eq!(of(&way), "ann@srv web", "the folder is not reported anew for an editor");
        way.found(Some(front("ssh")), true, at(3));
        way.reported(there("second"), at(4));
        assert_eq!(of(&way), "second web");
        way.found(Some(front("ssh")), true, at(5));
        way.found(None, true, at(6));
        assert_eq!(of(&way), "ann@srv", "back from there, without a word");
    }

    #[test]
    fn nothing_of_this_machine_is_said_of_another() {
        let all = |pane: &Pane| title(&formats("%u %h %D %B", ""), &Formats::default(), pane, &here(), Some(1));
        assert_eq!(all(&Pane { front: Some(&front("ssh srv")), ..PANE }).as_deref(), Some("srv"));
        let there = There { machine: "srv".into(), directory: "/home/me/x".into() };
        assert_eq!(all(&Pane { front: Some(&front("ssh srv")), there: Some(&there), ..PANE }).as_deref(), Some("srv /home/me/x"));
    }

    #[test]
    fn without_a_format_a_tab_has_no_title_from_here() {
        let none = Formats::default();
        assert_eq!(title(&none, &none, &PANE, &here(), Some(1)), None);
        let away = formats("", REMOTE);
        assert_eq!(title(&none, &away, &PANE, &here(), Some(1)), None);
        assert_eq!(title(&formats("%n", ""), &formats("%d", ""), &PANE, &here(), Some(1)).as_deref(), Some("bash"));
    }

    #[test]
    fn a_typed_name_comes_first_then_the_format_of_the_tab_and_then_that_of_the_profile() {
        let mut session = ori_mux::Session::default();
        session.open(ContentId(1), Place::NewWindow).unwrap();
        let id = session.windows()[0].tabs()[0].id();
        let all = ProfileFormats::from([(None, formats("all %d", "")), (Some("Work".into()), formats("work %d", ""))]);
        let called = |session: &ori_mux::Session, all: &ProfileFormats, profile| {
            let window = &session.windows()[0];
            super::called(window, &window.tabs()[0], all, |_| Some(Pane { profile, ..PANE }))
        };
        assert_eq!(called(&session, &ProfileFormats::new(), None), None);
        assert_eq!(called(&session, &all, None).as_deref(), Some("all ori"));
        assert_eq!(called(&session, &all, Some("Work")).as_deref(), Some("work ori"));
        assert_eq!(called(&session, &all, Some("Plain")), None, "a profile that has none, as it says");
        session.format_tab(id, formats("own %d %#", "")).unwrap();
        assert_eq!(called(&session, &all, Some("Work")).as_deref(), Some("own ori 1"));
        session.name_tab_for_now(id, Some("found".into())).unwrap();
        assert_eq!(called(&session, &all, None).as_deref(), Some("own ori 1"), "a name that a program found gives way");
        session.name_tab(id, Some("%d".into())).unwrap();
        assert_eq!(called(&session, &all, None), None, "a typed name is never read as a format");
        let tab = session.tab(id).unwrap();
        assert!(!is_formatted(tab, &all, None) && !is_asked(tab, &all, None));
    }

    #[test]
    fn the_command_that_ssh_runs_is_left_out_of_what_others_read() {
        let one = front("ssh srv secret");
        let of = |is_told| title(&formats("", "%h %c"), &Formats::default(), &Pane { front: Some(&one), is_told, ..PANE }, &here(), None);
        assert_eq!((of(false).as_deref(), of(true).as_deref()), (Some("srv secret"), Some("srv")));
    }

    #[test]
    fn both_texts_are_kept_while_one_goes_from_form_to_form() {
        let mut forming = Forming { tab: TabId(1), form: Form::Local, text: "%d".into(), other: "%h".into() };
        assert_eq!(forming.turn(), "%h");
        forming.text = "%H".into();
        assert_eq!(forming.texts(), ["%d", "%H"]);
        assert_eq!(forming.turn(), "%d");
        assert_eq!(forming.texts(), ["%d", "%H"]);
    }

    #[test]
    fn nothing_is_shown_beforehand_of_another_machine_while_one_is_here() {
        assert_eq!(preview("%n", Form::Local, &PANE, None).as_deref(), Some("bash"));
        assert_eq!(preview("%u", Form::Remote, &PANE, None), None);
        let far = Pane { front: Some(&front("ssh ann@srv")), ..PANE };
        assert_eq!(preview("%u", Form::Remote, &far, None).as_deref(), Some("ann"));
    }

    #[test]
    fn a_format_from_a_file_is_no_longer_than_one_that_is_typed() {
        assert_eq!(from_file(Some("%d\u{1b}[2J".into())).text(), "%d[2J");
        assert!(from_file(Some("x".repeat(MAX_FORMAT + 1))).is_empty() && from_file(None).is_empty());
    }

    #[test]
    fn the_system_is_asked_only_for_what_it_alone_knows() {
        let none = Formats::default();
        for (local, remote, is_asked) in [("", "", false), ("%# %w (%p) words", "", false), ("%n", "", true), ("%d", "", true), ("%h", "", true), ("%u", "", true), ("%B", "", true), ("", "%w", true), ("%w", "%w", true)] {
            assert_eq!(asks(&formats(local, remote), &none), is_asked, "{local} and {remote}");
            assert_eq!(asks(&none, &formats(local, remote)), is_asked, "{local} and {remote}");
        }
        assert!(!asks(&formats("%w", ""), &formats("%n", "")), "that of the settings is not used");
    }

    #[test]
    fn a_folder_on_another_machine_is_told_from_one_here() {
        let read = |reported: &str| There::read(reported, |m| m == "desk").map(|t| (t.machine, t.directory));
        let some = |machine: &str, directory: &str| Some((machine.to_string(), directory.to_string()));
        assert_eq!(read("file://srv/a%20b"), some("srv", "/a b"));
        assert_eq!(read("file://srv/"), some("srv", "/"));
        assert_eq!(read("file://srv/C:/work"), some("srv", "C:/work"));
        for none in ["file://desk/a", "file:///a", "file://localhost/a", "/a", "file://srv", "http://srv/a", ""] {
            assert_eq!(read(none), None, "{none}");
        }
    }

    #[test]
    fn a_tab_leaves_out_where_the_person_is_anyway() {
        let of = |title: &str| short(title.into(), "ann-desk");
        assert_eq!(of("ann@ann-desk:~/projects/deep"), "~/projects/deep");
        assert_eq!(of("ann@Ann-Desk.local: ~"), "~");
        for kept in ["ann@server:~/deep", "vim notes: ann@ann-desk", "ann@ann-desk:", "mail me@ann-desk:x", "zsh"] {
            assert_eq!(of(kept), kept);
        }
        assert_eq!(short("a@b:c".into(), ""), "a@b:c");
    }

    /// A window with a tab on another machine, one with a name that was found, and one that sleeps.
    fn some() -> (Session, Consoles, HashMap<ContentId, Was>) {
        let mut session = Session::default();
        session.open(ContentId(1), Place::NewWindow).unwrap();
        for n in [2, 3] {
            session.open(ContentId(n), Place::Bar(session.windows()[0].id(), n as usize - 1)).unwrap();
        }
        let found = session.windows()[0].tabs()[1].id();
        session.name_tab_for_now(found, Some("found".into())).unwrap();
        let mut consoles: Consoles = [1, 2].map(|n| (ContentId(n), console("").0)).into();
        let far = consoles.get_mut(&ContentId(1)).unwrap();
        far.way.found(Some(front("ssh srv hush")), false, Instant::now());
        far.set_title("what ssh says".into());
        (session, consoles, HashMap::from([(ContentId(3), Was { title: "of last time".into(), ..Was::default() })]))
    }

    const PLACES: [Where; 4] = [Where::Bar, Where::Preview, Where::List, Where::Desktop];

    #[test]
    fn a_tab_is_called_the_same_in_all_places() {
        let (mut session, consoles, asleep) = some();
        let mut called = |formats: &ProfileFormats, name: Option<&str>| {
            let first = session.windows()[0].tabs()[0].id();
            session.name_tab(first, name.map(String::from)).unwrap();
            let window = &session.windows()[0];
            let names = Names { consoles: &consoles, asleep: &asleep, formats };
            let of = |place| window.tabs().iter().map(|tab| names.of(window, tab, place)).collect::<Vec<_>>();
            let all = PLACES.map(of);
            assert!(all.iter().all(|a| *a == all[0]), "{all:?}");
            all[0].clone()
        };
        let none = ProfileFormats::new();
        assert_eq!(called(&none, None), ["what ssh says", "found", "of last time"]);
        let all = ProfileFormats::from([(None, formats("no. %#", "%H"))]);
        assert_eq!(called(&all, None), ["srv", "no. 2", "no. 3"], "a format comes before a name that was found");
        assert_eq!(called(&all, Some("mine")), ["mine", "no. 2", "no. 3"], "and a typed name before all");
    }

    #[test]
    fn no_place_that_shows_a_tab_puts_its_name_together_by_itself() {
        for (file, text) in [("painting", include_str!("painting.rs")), ("picture", include_str!("picture.rs")), ("window", include_str!("window.rs")), ("hearing", include_str!("hearing.rs")), ("overlay", include_str!("overlay.rs"))] {
            let code = text.split("#[cfg(test)]").next().unwrap();
            for own in [".tab_title()", "console.title()", ".formatted("] {
                assert!(!code.contains(own), "{file}.rs has {own}, and Names::of says what a tab is called");
            }
        }
    }

    #[test]
    fn what_ssh_runs_is_only_for_the_person_at_the_screen() {
        let (session, consoles, asleep) = some();
        let formats = ProfileFormats::from([(None, formats("", "%H %c"))]);
        let (window, names) = (&session.windows()[0], Names { consoles: &consoles, asleep: &asleep, formats: &formats });
        assert_eq!(PLACES.map(|place| names.of(window, &window.tabs()[0], place)), ["srv hush", "srv hush", "srv", "srv"]);
    }

    #[test]
    fn where_there_is_room_a_program_has_its_whole_title() {
        let (session, mut consoles, asleep) = some();
        consoles.get_mut(&ContentId(1)).unwrap().name_tab("ssh");
        let (window, formats) = (&session.windows()[0], ProfileFormats::new());
        let names = Names { consoles: &consoles, asleep: &asleep, formats: &formats };
        assert_eq!(PLACES.map(|place| names.of(window, &window.tabs()[0], place)), ["ssh", "what ssh says", "what ssh says", "what ssh says"]);
    }
}
