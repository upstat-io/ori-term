//! The headers of groups of tabs, how many tabs there is room for beside them, and in which
//! order they stand. How they are drawn is above.

use ori_mux::GroupId;
use ori_render::quad::Rgba;
use ori_ui::View;
use std::ops::Range;

pub struct GroupLook {
    pub id: GroupId,
    /// It may have none.
    pub name: String,
    pub color: Rgba,
    /// The place of the tab that it stands before, among those that have one in the bar.
    pub before: usize,
    pub folded: bool,
    /// How many of its tabs are folded away, and what they would show.
    pub hidden: usize,
    pub news: bool,
    pub failed: bool,
    pub receives: bool,
    /// In a bar, in logical pixels.
    pub width: f64,
}

/// The page with the active one, of tabs of which so many show at a time. Whole pages keep
/// them in their places while one goes from tab to tab. The last one may be shorter: filled up
/// with tabs of the one before, it would turn when one of those is clicked.
pub fn page(count: usize, active: usize, most: usize) -> Range<usize> {
    let first = active / most * most;
    first..(first + most).min(count)
}

/// What a group is called in words, where its colour is not seen.
pub fn called(name: &str) -> &str {
    if name.is_empty() { "Unnamed tab group" } else { name }
}

/// What a page shows of the headers. One that stands before its first tab comes with it, and
/// one whose tabs began on the page before stands at the start again.
pub fn on_page<'a>(headers: &'a [GroupLook], first: Option<GroupId>, count: usize, shown: &'a Range<usize>) -> impl Iterator<Item = &'a GroupLook> {
    headers.iter().filter(move |h| shown.contains(&h.before) || h.before >= count && shown.end >= count || h.before < shown.start && first == Some(h.id))
}

/// The page with the active one, and how many there are at a time at the most. That is the same
/// for every page, or a click on a tab in sight could turn it. `group` says which one a tab is
/// in, `takes` how much room a header needs, and `least` what a tab does.
pub fn paged(headers: &[GroupLook], count: usize, active: usize, group: impl Fn(usize) -> Option<GroupId>, takes: impl Fn(&GroupLook) -> f64, (room, least): (f64, f64)) -> (Range<usize>, usize) {
    let fits = |most: usize| {
        (0..count).step_by(most).all(|first| {
            let shown = first..(first + most).min(count);
            on_page(headers, group(first), count, &shown).map(&takes).sum::<f64>() + shown.len() as f64 * least <= room
        })
    };
    let most = ((room / least) as usize).clamp(1, count.max(1));
    let most = (1..=most).rev().find(|most| fits(*most)).unwrap_or(1);
    (page(count, active, most), most)
}

/// The headers and the tabs of a page in their order.
pub fn woven<A>(on: &[&GroupLook], shown: &Range<usize>, header: impl Fn(&GroupLook) -> View<A>, tab: impl Fn(usize) -> View<A>) -> Vec<View<A>> {
    let mut all = Vec::with_capacity(on.len() + shown.len());
    for place in shown.clone() {
        all.extend(on.iter().filter(|h| h.before == place || place == shown.start && h.before < place).map(|h| header(h)));
        all.push(tab(place));
    }
    all.extend(on.iter().filter(|h| h.before >= shown.end).map(|h| header(h)));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(id: u64, before: usize) -> GroupLook {
        GroupLook { id: GroupId(id), name: "work".into(), color: [0, 0, 0, 255], before, folded: false, hidden: 0, news: false, failed: false, receives: false, width: 60.0 }
    }

    /// Ten tabs, of which 2 to 6 are in group 1. Group 2 is folded away before tab 8, and group
    /// 3 after the last.
    fn bar() -> ([GroupLook; 3], impl Fn(usize) -> Option<GroupId>) {
        ([header(1, 2), header(2, 8), header(3, 10)], |tab| (2..7).contains(&tab).then_some(GroupId(1)))
    }

    #[test]
    fn no_click_on_a_tab_in_sight_turns_the_page_and_nothing_runs_over_its_room() {
        let (headers, group) = bar();
        for room in [1.0, 2.0, 3.0, 4.0, 5.0, 7.0, 12.0, 13.0, 40.0] {
            let pages: Vec<_> = (0..10).map(|active| paged(&headers, 10, active, &group, |_| 1.0, (room, 1.0)).0).collect();
            for (active, page) in pages.iter().enumerate() {
                assert!(page.contains(&active) && page.clone().all(|clicked| pages[clicked] == *page), "{room}: {page:?}");
                let rows = on_page(&headers, group(page.start), 10, page).count() + page.len();
                assert!(rows as f64 <= room || page.len() == 1, "{room}: {rows} rows");
            }
        }
        assert_eq!(paged(&headers, 10, 0, &group, |_| 1.0, (13.0, 1.0)), (0..10, 10));
        assert!(paged(&headers, 10, 0, &group, |_| 1.0, (12.0, 1.0)).1 < 10);
    }

    #[test]
    fn a_page_shows_the_header_of_its_first_tab_and_ends_with_none_of_the_next() {
        let (headers, group) = bar();
        let on = |page: Range<usize>| on_page(&headers, group(page.start), 10, &page).map(|h| h.id.0).collect::<Vec<_>>();
        assert_eq!([on(0..2), on(0..3), on(3..6), on(6..8), on(7..8), on(8..10), on(0..10)], [vec![], vec![1], vec![1], vec![1], vec![], vec![2, 3], vec![1, 2, 3]]);
    }

    #[test]
    fn headers_stand_before_their_tabs() {
        let (headers, group) = bar();
        let order = |page: Range<usize>| {
            let on: Vec<_> = on_page(&headers, group(page.start), 10, &page).collect();
            let said = std::cell::RefCell::new(Vec::new());
            let note = |what: String| {
                said.borrow_mut().push(what);
                View::<()>::empty()
            };
            assert_eq!(woven(&on, &page, |h| note(format!("g{}", h.id.0)), |tab| note(tab.to_string())).len(), on.len() + page.len());
            said.take().join(" ")
        };
        assert_eq!(order(0..10), "0 1 g1 2 3 4 5 6 7 g2 8 9 g3");
        assert_eq!(order(4..8), "g1 4 5 6 7");
    }
}
