//! What a person arranged: which tab stands where, and what they gave it. Such changes are rare
//! and small, so they are written at once, however they were made.

use ori_mux::title::Formats;
use ori_mux::{ContentId, Group, Name, Session, TabColors, TabId, WindowId};

#[derive(Debug, PartialEq)]
struct Placed {
    tab: TabId,
    given: Given,
    panes: Vec<ContentId>,
}

#[derive(Debug, PartialEq)]
struct Given {
    window: WindowId,
    name: Option<String>,
    colors: TabColors,
    formats: Formats,
    group: Option<Group>,
}

/// How it was when it was last looked at.
#[derive(Default)]
pub struct Arranged(Vec<Placed>);

impl Arranged {
    /// Whether the person arranged something since the last time. While they drag nothing counts,
    /// and at the end all of it does.
    pub fn differs(&mut self, session: &Session, dragging: bool) -> bool {
        if dragging {
            return false;
        }
        let now = placed(session);
        // Most of what happens to a session arranges nothing.
        now != self.0 && {
            let before = std::mem::replace(&mut self.0, now);
            differ(&before, &self.0)
        }
    }
}

fn placed(session: &Session) -> Vec<Placed> {
    let mut windows: Vec<_> = session.windows().iter().collect();
    // The first is the one with the keyboard, which nobody arranged.
    windows.sort_by_key(|w| w.id());
    let of = |window: &ori_mux::Window| {
        let one = |tab: &ori_mux::Tab| {
            let name = match tab.named() {
                Some(Name::Given(name)) => Some(name.clone()),
                // One that a program found may change with every command.
                Some(Name::Auto { .. }) | None => None,
            };
            let group = tab.group().and_then(|g| window.group(g)).cloned();
            Placed { tab: tab.id(), given: Given { window: window.id(), name, colors: tab.colors().clone(), formats: tab.formats().clone(), group }, panes: tab.panes().iter().map(|p| p.content).collect() }
        };
        window.tabs().iter().map(one).collect::<Vec<_>>()
    };
    windows.into_iter().flat_map(of).collect()
}

/// Looks only at the panes that are in both. One that began has yet to say where it is. One that
/// ended may be the first of all to go, as when the person logs out, and what is written has to
/// stay as it was before that.
fn differ(before: &[Placed], now: &[Placed]) -> bool {
    fn shared<'a>(of: &'a [Placed], other: &'a [Placed]) -> impl Iterator<Item = (ContentId, TabId, &'a Given)> {
        let is_there = |content: &ContentId| other.iter().any(|t| t.panes.contains(content));
        of.iter().flat_map(move |t| t.panes.iter().filter(move |c| is_there(c)).map(|c| (*c, t.tab, &t.given)))
    }
    !shared(before, now).eq(shared(now, before))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_mux::{Part, Place, Side};

    /// A window with four tabs that was looked at.
    fn begun() -> (Session, Vec<TabId>, Arranged) {
        let mut session = Session::default();
        session.open(ContentId(0), Place::NewWindow).unwrap();
        let home = session.windows()[0].id();
        (1..4).for_each(|at| drop(session.open(ContentId(at), Place::Bar(home, at as usize)).unwrap()));
        let tabs = session.windows()[0].tabs().iter().map(|t| t.id()).collect();
        let mut arranged = Arranged::default();
        assert!(!arranged.differs(&session, false), "nobody arranged how it began");
        (session, tabs, arranged)
    }

    #[test]
    fn whatever_a_person_gives_a_tab_or_group_counts_once() {
        type Change = fn(&mut Session, &[TabId]);
        let changes: [(&str, Change); 10] = [
            ("name", |s, t| s.name_tab(t[0], Some("mine".into())).unwrap()),
            ("color", |s, t| s.dress_tab(t[0], TabColors { back: Some("red".into()), ..TabColors::default() }).unwrap()),
            ("group", |s, t| drop(s.make_group(&t[..2], "work".into(), None).unwrap())),
            ("fold", |s, _| s.fold_group(group(s), true).unwrap()),
            ("name of the group", |s, _| s.name_group(group(s), "play".into()).unwrap()),
            ("color of the group", |s, _| s.color_group(group(s), Some("blue".into())).unwrap()),
            ("out of the group", |s, t| drop(s.leave_group(&t[..1]).unwrap())),
            ("order", |s, t| drop(s.rearrange(Part::Tab(t[3]), Place::Bar(s.windows()[0].id(), 0)).unwrap())),
            ("window", |s, t| drop(s.rearrange(Part::Tab(t[3]), Place::NewWindow).unwrap())),
            ("tab of a pane", |s, t| drop(s.rearrange(Part::Tab(t[2]), Place::Edge(t[0], Side::Right)).unwrap())),
        ];
        fn group(session: &Session) -> ori_mux::GroupId {
            session.windows()[0].groups()[0].id()
        }
        let (mut session, tabs, mut arranged) = begun();
        for (what, change) in changes {
            change(&mut session, &tabs);
            assert!(arranged.differs(&session, false), "{what}");
            assert!(!arranged.differs(&session, false), "{what}, once more");
        }
    }

    #[test]
    fn what_begins_ends_or_has_the_keyboard_is_not_arranged() {
        let (mut session, tabs, mut arranged) = begun();
        let home = session.windows()[0].id();
        session.make_group(&tabs[2..], "work".into(), None).unwrap();
        assert!(arranged.differs(&session, false));
        session.focus_tab(tabs[1]).unwrap();
        assert!(!arranged.differs(&session, false), "another tab is in view");
        session.name_tab_for_now(tabs[1], Some("vim".into())).unwrap();
        assert!(!arranged.differs(&session, false), "a program found a name");
        session.open(ContentId(9), Place::Bar(home, 1)).unwrap();
        assert!(!arranged.differs(&session, false), "one began in the middle");
        for tab in [tabs[0], tabs[3], tabs[2]] {
            session.close(Part::Tab(tab)).unwrap();
            assert!(!arranged.differs(&session, false), "a shell ended");
        }
        session.open(ContentId(10), Place::NewWindow).unwrap();
        assert!(!arranged.differs(&session, false), "a window began, and is the first now");
    }

    #[test]
    fn a_tab_that_is_dragged_along_the_bar_counts_at_the_end_and_not_at_each_step() {
        let (mut session, tabs, mut arranged) = begun();
        let home = session.windows()[0].id();
        let before = session.clone();
        for gap in [2, 3, 4] {
            session.rearrange(Part::Tab(tabs[0]), Place::Bar(home, gap)).unwrap();
            assert!(!arranged.differs(&session, true), "at {gap}");
        }
        assert!(arranged.differs(&session, false), "it was let go");
        assert!(!arranged.differs(&session, false));
        // One that is brought back where it was has moved nothing.
        assert!(!arranged.differs(&before, true));
        assert!(!arranged.differs(&session, false));
    }
}
