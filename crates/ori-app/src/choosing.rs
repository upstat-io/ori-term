//! Several tabs chosen at once: which click chooses, and which tabs a command then means.
//!
//! The person's own ways to a command, which are keys, the palette and the menu of a chosen tab,
//! mean all that is chosen. They name the tabs before anything is asked, so that a question is
//! about exactly those that then close. A script means what it says, and never the choice.

pub mod acts;

use ori_core::{Kind, Schema, Values};
use ori_mux::{Session, TabId, Window};
use ori_vt::input::Mods;
use serde_json::{Value, json};

/// Held to choose one tab more, or one less.
const ONE: Mods = if cfg!(target_os = "macos") { Mods::SUPER } else { Mods::CTRL };

/// Whether a click with these keys held chooses, and then whether all up to the tab. None is a
/// click as any other.
pub fn chooses(mods: Mods) -> Option<bool> {
    if mods == ONE {
        Some(false)
    } else {
        // Whoever holds both means a range as well.
        (mods == Mods::SHIFT || mods == Mods::SHIFT.with(ONE)).then_some(true)
    }
}

/// Lets a command be about several tabs.
pub fn naming_tabs(schema: Schema) -> Schema {
    let ids = Kind::Integer { min: 0, max: i64::MAX }.list();
    schema.with_default("tabs", ids, json!([]), "List of tab IDs to act on at once. If empty, the action uses `tab` instead. IDs of tabs that are already closed are skipped.")
}

/// How a command is told which tabs it is about.
pub fn naming(tabs: &[TabId]) -> (String, Value) {
    match tabs {
        [one] => ("tab".into(), json!(one.0)),
        all => ("tabs".into(), json!(all.iter().map(|t| t.0).collect::<Vec<_>>())),
    }
}

/// The tabs that a command names in `tabs`, or none if it names none there. Those that closed since
/// are left out: while a question waited one may have ended by itself, and no other goes for it.
fn named(session: &Session, given: &Values) -> Option<Vec<TabId>> {
    let ids = given.get("tabs")?.as_array().filter(|ids| !ids.is_empty())?;
    Some(ids.iter().filter_map(Value::as_u64).map(TabId).filter(|t| session.tab(*t).is_some()).collect())
}

/// Has a command that can be about several tabs be about all that are chosen, unless it says itself
/// which it means.
fn fill(takes: &Schema, window: &Window, given: &mut Values) {
    let says = |name: &str| given.get(name).is_some_and(|v| !v.is_null() && *v != json!([]));
    if window.has_choice() && takes.0.iter().any(|f| f.name == "tabs") && !says("tab") && !says("tabs") {
        given.extend([naming(&window.chosen().map(|t| t.id()).collect::<Vec<_>>())]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_mux::{ContentId, Part, Place};

    /// A window with so many tabs, the first of them active.
    fn window(count: u64) -> (Session, Vec<TabId>) {
        let mut session = Session::default();
        session.open(ContentId(0), Place::NewWindow).unwrap();
        let home = session.windows()[0].id();
        (1..count).for_each(|at| drop(session.open(ContentId(at), Place::Bar(home, at as usize)).unwrap()));
        let tabs: Vec<_> = session.windows()[0].tabs().iter().map(|t| t.id()).collect();
        session.focus_tab(tabs[0]).unwrap();
        (session, tabs)
    }

    fn filled(command: &str, session: &Session, mut given: Value) -> Value {
        let registry = crate::commands::registry();
        fill(&registry.command(command).unwrap().arguments, &session.windows()[0], given.as_object_mut().unwrap());
        given
    }

    #[test]
    fn a_click_chooses_with_the_keys_that_other_apps_have_for_it() {
        assert_eq!([chooses(ONE), chooses(Mods::SHIFT), chooses(ONE.with(Mods::SHIFT))], [Some(false), Some(true), Some(true)]);
        assert_eq!([Mods::default(), Mods::ALT, crate::pointer::DRAG].map(chooses), [None; 3]);
    }

    #[test]
    fn what_the_person_runs_is_about_all_that_are_chosen_unless_it_says_which() {
        let (mut session, tabs) = window(3);
        assert_eq!(filled("tab.close", &session, json!({})), json!({}));
        session.choose(tabs[2]).unwrap();
        let both = json!([tabs[0].0, tabs[2].0]);
        for command in ["tab.close", "tab.color", "tab.to_window", "group.new", "group.add", "group.remove"] {
            assert_eq!(filled(command, &session, json!({}))["tabs"], both, "{command}");
            assert_eq!(filled(command, &session, json!({ "tab": null, "tabs": [] }))["tabs"], both, "{command}");
            assert_eq!(filled(command, &session, json!({ "tab": 7 })), json!({ "tab": 7 }), "{command}");
            assert_eq!(filled(command, &session, json!({ "tabs": [7] })), json!({ "tabs": [7] }), "{command}");
        }
        assert_eq!(filled("tab.rename", &session, json!({})), json!({}));
        assert_eq!(filled("tab.color", &session, json!({ "part": "text" })), json!({ "part": "text", "tabs": both }));
    }

    #[test]
    fn what_closed_while_a_question_waited_has_no_other_close_in_its_place() {
        let (mut session, tabs) = window(5);
        session.choose(tabs[1]).unwrap();
        session.choose(tabs[2]).unwrap();
        let asked = filled("tab.close", &session, json!({}));
        let given = asked.as_object().unwrap();
        assert_eq!(named(&session, given), Some(tabs[..3].to_vec()));
        // One ends, one goes to another window, and the choice is gone.
        session.close(Part::Tab(tabs[0])).unwrap();
        session.rearrange(Part::Tab(tabs[1]), Place::NewWindow).unwrap();
        session.focus_tab(tabs[4]).unwrap();
        let mut left = named(&session, given).unwrap();
        left.sort_unstable();
        assert_eq!(left, tabs[1..3]);
        session.take_out_tabs(&left).unwrap();
        // None is left, which is not the same as naming none.
        assert_eq!(named(&session, given), Some(Vec::new()));
        let stay: Vec<_> = session.windows().iter().flat_map(|w| w.tabs()).map(|t| t.id()).collect();
        assert_eq!(stay, tabs[3..]);
        assert_eq!(named(&session, json!({ "tabs": [] }).as_object().unwrap()), None);
    }

    #[test]
    fn what_came_to_a_new_window_closes_one_by_one_again() {
        let (mut session, tabs) = window(4);
        session.choose(tabs[1]).unwrap();
        let before = session.clone();
        session.move_tabs(&tabs[..2], Place::NewWindow).unwrap();
        assert!(session.end_choice_moved(tabs[0], &before));
        // The window that has the keyboard is the first.
        assert_eq!(session.windows()[0].tabs().len(), 2);
        assert_eq!(filled("tab.close", &session, json!({})), json!({}));
    }
}
