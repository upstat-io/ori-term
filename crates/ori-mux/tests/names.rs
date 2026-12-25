//! What tabs are called that were joined and pulled apart again.

use ori_mux::{ContentId, Part, Place, SavedSession, Session, Side, TabId};

/// A window with two tabs of these names, and the panes of each.
fn two(names: [Option<&str>; 2]) -> (Session, [ori_mux::PaneId; 2], [TabId; 2]) {
    let mut session = Session::default();
    let first = session.open(ContentId(1), Place::NewWindow).unwrap().0;
    let window = session.windows()[0].id();
    let second = session.open(ContentId(2), Place::Bar(window, 1)).unwrap().0;
    let tabs = [0, 1].map(|n| session.windows()[0].tabs()[n].id());
    for (tab, name) in tabs.into_iter().zip(names) {
        session.name_tab(tab, name.map(String::from)).unwrap();
    }
    (session, [first, second], tabs)
}

fn shown(session: &mut Session, pane: ori_mux::PaneId) -> Option<String> {
    session.focus_pane(pane).unwrap();
    session.windows().iter().flat_map(|w| w.tabs()).find(|t| t.focused() == pane).unwrap().name().map(String::from)
}

#[test]
fn a_tab_goes_by_the_part_that_has_the_keyboard_and_each_part_takes_its_name_along() {
    let (mut session, [one, two], tabs) = two([Some("one"), Some("two")]);
    session.rearrange(Part::Tab(tabs[1]), Place::Beside(one, Side::Right)).unwrap();
    assert_eq!((shown(&mut session, one).as_deref(), shown(&mut session, two).as_deref()), (Some("one"), Some("two")));

    // It is the same after a restart.
    let saved = serde_json::to_string(&SavedSession::from(&session).map(|c| c.0)).unwrap();
    let again: SavedSession<u64> = serde_json::from_str(&saved).unwrap();
    let mut again = Session::try_from(again.map(ContentId)).unwrap();
    let panes: Vec<_> = again.panes().map(|(p, _)| p.id).collect();
    assert_eq!((shown(&mut again, panes[0]).as_deref(), shown(&mut again, panes[1]).as_deref()), (Some("one"), Some("two")));

    // Whichever is pulled out has its own again, and so has the one that stays.
    for part in [one, two] {
        let mut session = session.clone();
        session.rearrange(Part::Pane(part), Place::NewWindow).unwrap();
        assert_eq!((shown(&mut session, one).as_deref(), shown(&mut session, two).as_deref()), (Some("one"), Some("two")));
    }
}

#[test]
fn a_tab_without_a_name_goes_by_its_programs_beside_one_that_has_one() {
    let (mut session, [one, two], tabs) = two([None, Some("two")]);
    session.rearrange(Part::Tab(tabs[1]), Place::Edge(tabs[0], Side::Bottom)).unwrap();
    assert_eq!((shown(&mut session, one), shown(&mut session, two).as_deref()), (None, Some("two")));
    session.name_tab(tabs[0], None).unwrap();
    assert_eq!((shown(&mut session, one), shown(&mut session, two)), (None, None));
}

#[test]
fn a_name_given_to_a_tab_stays_over_its_own_panes_and_one_that_left_and_came_back() {
    let (mut session, [one, _], tabs) = two([Some("mine"), None]);
    let new = session.open(ContentId(3), Place::Beside(one, Side::Right)).unwrap().0;
    assert_eq!(shown(&mut session, new).as_deref(), Some("mine"));
    session.rearrange(Part::Pane(new), Place::NewWindow).unwrap();
    assert_eq!((shown(&mut session, new), shown(&mut session, one).as_deref()), (None, Some("mine")));
    session.rearrange(Part::Pane(new), Place::Beside(one, Side::Left)).unwrap();
    assert_eq!(shown(&mut session, new).as_deref(), Some("mine"));
    session.name_tab(tabs[0], Some("other".into())).unwrap();
    assert_eq!(shown(&mut session, one).as_deref(), Some("other"));
}
