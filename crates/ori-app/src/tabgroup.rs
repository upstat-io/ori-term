//! Which group of tabs a command means, and where that goes. Lone tabs and whole groups are the
//! steps here, as they are for the eye.

pub mod acts;

use ori_mux::{Carried, Group, GroupId, Part, Session, Tab, TabId, Window};
use std::ops::Range;

/// The place at `by` steps from another among so many, going round at the ends.
fn round(from: usize, by: i64, all: usize) -> usize {
    (from as i64 + by).rem_euclid(all as i64) as usize
}

/// The gap that a group goes to if it moves so many steps along its bar. None if it stays.
fn shifted(window: &Window, group: GroupId, by: i64) -> Option<usize> {
    let mut end = 0;
    let steps: Vec<_> = window.tabs().chunk_by(|a, b| a.group().is_some() && a.group() == b.group()).map(|step| {
        end += step.len();
        (step[0].group(), end - step.len()..end)
    }).collect();
    let own = steps.iter().position(|(id, _)| *id == Some(group))?;
    let to = (own as i64 + by).clamp(0, steps.len() as i64 - 1) as usize;
    let gaps = &steps[to].1;
    (to != own).then_some(if to > own { gaps.end } else { gaps.start })
}

/// The group that is `by` groups further along the bar, going round at its ends. From a tab
/// without one the first step leads to the group beside it.
fn beside(window: &Window, by: i64) -> Option<GroupId> {
    let (groups, active) = (window.groups(), window.active());
    let place = match active.group() {
        Some(own) => round(groups.iter().position(|g| g.id() == own)?, by, groups.len()),
        None if groups.is_empty() || by == 0 => return None,
        None => {
            let ahead = window.tabs().iter().take_while(|t| t.id() != active.id());
            let before = groups.iter().filter(|g| ahead.clone().any(|t| t.group() == Some(g.id()))).count();
            round(before, by - i64::from(by > 0), groups.len())
        }
    };
    Some(groups[place].id())
}

/// The group with a number, counted from 1, or from the last one if it is below 0.
fn numbered(window: &Window, number: i64) -> Option<GroupId> {
    let groups = window.groups();
    let index = if number < 0 { groups.len() as i64 + number } else { number - 1 };
    groups.get(usize::try_from(index).ok()?).map(Group::id)
}

/// The tab of a group to come back to.
fn last_used(window: &Window, group: GroupId) -> Option<TabId> {
    window.recent().iter().copied().find(|id| window.members(group).iter().any(|t| t.id() == *id))
}

/// The groups that at least one of these tabs could go into, those of their own window first.
pub fn open_to<'a>(session: &'a Session, tabs: &[TabId]) -> Vec<(&'a Window, &'a Group)> {
    let holds = |w: &Window| w.tabs().iter().any(|t| tabs.contains(&t.id()));
    let has_all = |g: &Group| tabs.iter().all(|t| session.tab(*t).and_then(Tab::group) == Some(g.id()));
    let mut windows: Vec<_> = session.windows().iter().collect();
    windows.sort_by_key(|w| !holds(w));
    windows.into_iter().flat_map(|w| w.groups().iter().map(move |g| (w, g))).filter(|(_, g)| !has_all(g)).collect()
}

/// The place that a dragged tab gets on the page after the one that shows, or before it: the
/// last there. Once the pointer moves on into the bar the tab is under it.
fn turned(count: usize, shown: &Range<usize>, onwards: bool) -> usize {
    if onwards { (shown.end + shown.len()).min(count) - 1 } else { shown.start.saturating_sub(1) }
}

/// The gap among all tabs of a window that something dragged goes to when it turns the page.
/// `shown` counts only tabs that have a place in the bar. None if there is nothing to go past.
pub fn turned_to(window: &Window, carried: Carried, shown: &Range<usize>, onwards: bool) -> Option<usize> {
    let gap = |own: &[TabId], place: usize| {
        let other = window.shown().filter(|t| !own.contains(&t.id())).nth(place);
        other.and_then(|other| window.tabs().iter().position(|t| t.id() == other.id())).unwrap_or(window.tabs().len())
    };
    let count = window.shown().count();
    match carried {
        Carried::Part(Part::Tab(tab)) => {
            let here = window.tabs().iter().any(|t| t.id() == tab);
            let place = turned(count + usize::from(!here), shown, onwards);
            Some(gap(&[tab], place))
        }
        Carried::Part(_) => None,
        Carried::Group(_) | Carried::Chosen(_) => {
            let own: Vec<_> = match carried {
                Carried::Group(group) => window.members(group).iter().map(Tab::id).collect(),
                Carried::Chosen(tab) if !window.is_chosen(tab) => window.tabs().iter().map(Tab::id).filter(|t| *t == tab).collect(),
                _ => window.chosen().map(Tab::id).collect(),
            };
            let others = count - window.shown().filter(|t| own.contains(&t.id())).count();
            let before = own.first().map(|first| window.tabs().iter().take_while(|t| t.id() != *first).filter(|t| window.shows(t)).count());
            // They may be longer than a page, and have to get past something all the same.
            let place = match (before, onwards) {
                (Some(before), true) if before < others => shown.end.max(before + 1).min(others),
                (Some(before), false) if before > 0 => shown.start.saturating_sub(shown.len()).min(before - 1),
                (Some(_), _) => return None,
                (None, true) => shown.end.min(others),
                (None, false) => shown.start.saturating_sub(shown.len()),
            };
            let gap = gap(&own, place);
            // Within another group it would go to the nearer side of that, which may be where it is.
            let group = |at: usize| window.tabs().get(at).and_then(Tab::group);
            let Some(other) = group(gap).filter(|g| gap > 0 && group(gap - 1) == Some(*g)) else { return Some(gap) };
            let first = window.tabs().iter().position(|t| t.group() == Some(other))?;
            Some(if onwards { first + window.members(other).len() } else { first })
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::chrome::groups::{GroupLook, paged};
    use ori_mux::{ContentId, Place, Row};

    /// A window with a tab for each letter. Those that are the same and no dot are a group.
    pub fn window(letters: &str) -> (Session, Vec<GroupId>) {
        let mut session = Session::default();
        add(&mut session, letters);
        let ids = groups(&mut session, letters);
        (session, ids)
    }

    fn add(session: &mut Session, letters: &str) {
        let first = session.panes().count() as u64;
        session.open(ContentId(first), Place::NewWindow).unwrap();
        let home = session.windows()[0].id();
        for at in 1..letters.len() {
            session.open(ContentId(first + at as u64), Place::Bar(home, at)).unwrap();
        }
    }

    fn groups(session: &mut Session, letters: &str) -> Vec<GroupId> {
        let tabs: Vec<_> = session.windows()[0].tabs().iter().map(Tab::id).collect();
        let mut names: Vec<_> = letters.chars().filter(|c| *c != '.').collect();
        names.dedup();
        names.into_iter().map(|name| {
            let own: Vec<_> = letters.chars().zip(&tabs).filter(|(c, _)| *c == name).map(|(_, t)| *t).collect();
            session.make_group(&own, name.into(), None).unwrap().0
        }).collect()
    }

    fn go_to(session: &mut Session, at: usize) {
        let tab = session.windows()[0].tabs()[at].id();
        session.focus_tab(tab).unwrap();
    }

    #[test]
    fn a_group_steps_over_lone_tabs_and_whole_groups() {
        let (session, ids) = window("a.bbbcc.");
        let to = |group: usize, by| shifted(&session.windows()[0], ids[group], by);
        assert_eq!([to(0, 1), to(0, 2), to(0, 9)], [Some(2), Some(5), Some(8)]);
        assert_eq!([to(1, 1), to(1, -1), to(1, -2), to(1, 0)], [Some(7), Some(1), Some(0), None]);
        assert_eq!([to(0, -1), to(2, 1), to(2, 2)], [None, Some(8), Some(8)]);
        for (group, by) in [(0, 1), (0, 9), (1, -2), (2, 1), (2, -1)] {
            let mut moved = session.clone();
            let home = moved.windows()[0].id();
            assert!(moved.move_group(ids[group], Place::Bar(home, to(group, by).unwrap())).is_ok(), "{group} by {by}");
        }
    }

    #[test]
    fn a_dragged_tab_comes_to_every_page_and_back() {
        use crate::chrome::groups::page;
        for (count, most) in [(40, 11), (40, 3), (12, 11), (22, 11), (3, 1)] {
            let (mut shown, mut seen) = (page(count, 0, most), vec![0]);
            while shown.end < count {
                let to = turned(count, &shown, true);
                shown = page(count, to, most);
                assert_eq!(to, shown.end - 1);
                seen.push(shown.start);
            }
            assert_eq!(seen.len(), count.div_ceil(most));
            while shown.start > 0 {
                let to = turned(count, &shown, false);
                shown = page(count, to, most);
                assert_eq!((to, shown.len()), (shown.end - 1, most));
                seen.pop();
            }
            assert_eq!(seen, [0], "as many back as onwards");
        }
    }

    /// Which tabs that have a place a list shows, with room for so many rows.
    fn page(window: &Window, rows: f64) -> Range<usize> {
        let mut before = 0;
        let mut headers = Vec::new();
        for row in window.rows() {
            match row {
                Row::Tab(_) => before += 1,
                Row::Header(id) => headers.push(GroupLook { id, name: String::new(), color: [0; 4], before, folded: false, hidden: 0, news: false, failed: false, receives: false, width: 0.0 }),
            }
        }
        let tabs: Vec<_> = window.shown().collect();
        let active = tabs.iter().position(|t| t.id() == window.active().id()).unwrap();
        paged(&headers, tabs.len(), active, |at| tabs.get(at)?.group(), |_| 1.0, (rows, 1.0)).0
    }

    #[test]
    fn a_tab_that_turns_pages_gets_to_either_end_past_every_group() {
        for (letters, folded) in [("..........", false), (".aaaaaa..b", false), (".aa.bbbb.cc..", true), ("aaaaaaaaa.", false)] {
            for rows in [2.0, 3.0, 5.0] {
                let (mut session, ids) = window(letters);
                ids.iter().for_each(|id| session.fold_group(*id, folded).unwrap());
                go_to(&mut session, letters.len() - 1);
                let tab = session.windows()[0].active().id();
                let place = |s: &Session| s.windows()[0].shown().position(|t| t.id() == tab).unwrap();
                for onwards in [false, true] {
                    loop {
                        let home = &session.windows()[0];
                        let shown = page(home, rows);
                        if if onwards { shown.end == home.shown().count() } else { shown.start == 0 } {
                            break;
                        }
                        let (was, to) = (place(&session), Place::Bar(home.id(), turned_to(home, Carried::Part(Part::Tab(tab)), &shown, onwards).unwrap()));
                        session.rearrange(Part::Tab(tab), to).unwrap();
                        assert!(if onwards { place(&session) > was } else { place(&session) < was }, "{letters}, {rows} rows, onwards {onwards}: from {was} to {}", place(&session));
                    }
                }
            }
        }
    }

    #[test]
    fn a_group_that_turns_pages_goes_past_the_others_however_long_it_is() {
        for (letters, folded) in [("aa........", false), ("aaaaaaa.bbbb..", false), ("aaa.bbb.cc...", true)] {
            for rows in [2.0, 3.0, 5.0] {
                let (mut session, ids) = window(letters);
                ids.iter().for_each(|id| session.fold_group(*id, folded).unwrap());
                let first = |s: &Session| s.windows()[0].tabs().iter().position(|t| t.group() == Some(ids[0])).unwrap();
                let end = letters.len() - session.windows()[0].members(ids[0]).len();
                for (onwards, wanted) in [(true, end), (false, 0)] {
                    loop {
                        // As a drag does it, so that the page follows.
                        let tab = session.windows()[0].members(ids[0])[0].id();
                        session.focus_tab(tab).unwrap();
                        let home = &session.windows()[0];
                        let Some(gap) = turned_to(home, Carried::Group(ids[0]), &page(home, rows), onwards) else { break };
                        let (was, to) = (first(&session), Place::Bar(home.id(), gap));
                        session.move_group(ids[0], to).unwrap();
                        assert!(if onwards { first(&session) > was } else { first(&session) < was }, "{letters}, {rows} rows, onwards {onwards}: from {was}");
                    }
                    assert_eq!(first(&session), wanted, "{letters}, {rows} rows, onwards {onwards}");
                }
            }
        }
    }

    #[test]
    fn chosen_tabs_that_turn_pages_get_to_either_end_and_the_page_with_them() {
        for (letters, chosen, folded) in [("..........", &[1, 4, 5][..], false), ("..aaa...bb..", &[0, 6], false), ("aaa.bbb.cc...", &[3, 7, 10, 11], true)] {
            for rows in [2.0, 3.0, 5.0] {
                let (mut session, ids) = window(letters);
                ids.iter().for_each(|id| session.fold_group(*id, folded).unwrap());
                let tabs: Vec<_> = chosen.iter().map(|at| session.windows()[0].tabs()[*at].id()).collect();
                session.focus_tab(tabs[0]).unwrap();
                tabs[1..].iter().for_each(|t| session.choose(*t).unwrap());
                for onwards in [true, false] {
                    let first = |s: &Session| s.windows()[0].tabs().iter().position(|t| t.id() == tabs[0]).unwrap();
                    loop {
                        let home = &session.windows()[0];
                        let Some(gap) = turned_to(home, Carried::Chosen(tabs[1]), &page(home, rows), onwards) else { break };
                        let (was, to) = (first(&session), Place::Bar(home.id(), gap));
                        session.move_tabs(&tabs, to).unwrap();
                        assert!(if onwards { first(&session) > was } else { first(&session) < was }, "{letters}, {rows} rows, onwards {onwards}: from {was}");
                    }
                    // Past a folded group at the end no page has to turn, as its header is in sight.
                    let order: Vec<_> = session.windows()[0].shown().map(Tab::id).collect();
                    assert!(if onwards { order.ends_with(&tabs) } else { order.starts_with(&tabs) }, "{letters}, {rows} rows, onwards {onwards}");
                }
            }
        }
    }

    #[test]
    fn the_next_group_is_the_one_beside_and_the_ends_meet() {
        let (mut session, ids) = window(".aa.bb.");
        for (from, by, to) in [(0, 1, 0), (0, -1, 1), (0, 2, 1), (1, 1, 1), (2, -1, 1), (3, 1, 1), (3, -1, 0), (5, 1, 0), (6, 1, 0), (6, -1, 1), (4, 2, 1)] {
            go_to(&mut session, from);
            assert_eq!(beside(&session.windows()[0], by), Some(ids[to]), "from {from} by {by}");
        }
        assert_eq!(beside(&session.windows()[0], 0), Some(ids[1]));
        go_to(&mut session, 3);
        assert_eq!(beside(&session.windows()[0], 0), None);
        let (none, _) = window("..");
        assert_eq!((beside(&none.windows()[0], 1), numbered(&none.windows()[0], 1)), (None, None));
    }

    #[test]
    fn groups_are_counted_from_either_end() {
        let (session, ids) = window("aa.b.c");
        let at = |number| numbered(&session.windows()[0], number);
        assert_eq!([at(1), at(3), at(-1), at(-3)], [Some(ids[0]), Some(ids[2]), Some(ids[2]), Some(ids[0])]);
        assert_eq!([at(0), at(4), at(-4)], [None; 3]);
    }

    #[test]
    fn one_comes_back_to_the_tab_of_a_group_that_was_used_last() {
        let (mut session, ids) = window("aaa.");
        go_to(&mut session, 1);
        go_to(&mut session, 3);
        let home = &session.windows()[0];
        assert_eq!(last_used(home, ids[0]), Some(home.tabs()[1].id()));
    }

    #[test]
    fn a_tab_is_offered_every_group_but_its_own_and_those_of_its_window_first() {
        let (mut session, mut ids) = window("ab.");
        let (lone, member) = (session.windows()[0].tabs()[2].id(), session.windows()[0].tabs()[0].id());
        // The other window was used last.
        add(&mut session, "c");
        ids.extend(groups(&mut session, "c"));
        // Of several one is enough that is not in it yet.
        assert_eq!(open_to(&session, &[lone, member]).len(), ids.len());
        let offered = |tab| open_to(&session, &[tab]).into_iter().map(|(_, g)| g.id()).collect::<Vec<_>>();
        assert_eq!(offered(lone), ids);
        assert_eq!(offered(member), ids[1..]);
        assert_eq!(offered(session.windows()[0].tabs()[0].id()), ids[..2]);
    }
}
