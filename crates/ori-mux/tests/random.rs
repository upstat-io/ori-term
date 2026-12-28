//! Long random histories, with everything that must hold checked after each step.

use ori_mux::*;
use std::collections::{BTreeMap, BTreeSet};

const HISTORIES: u64 = 520;
const STEPS: usize = 330;

/// xorshift64*
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        ((self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) % limit.max(1) as u64) as usize
    }

    fn pick<T: Copy>(&mut self, from: &[T]) -> Option<T> {
        from.get(self.below(from.len())).copied()
    }
}

/// The tree of a tab, and those that float over it.
fn trees(tab: &Tab) -> impl Iterator<Item = &Node> {
    std::iter::once(tab.root()).chain(tab.floats().iter().map(|f| f.root()))
}

fn splits(node: &Node, out: &mut Vec<SplitId>) {
    if let Node::Split(split) = node {
        out.push(split.id());
        split.children().for_each(|(_, n)| splits(n, out));
    }
}

/// Everything there is, and now and then something there is not.
struct Things {
    windows: Vec<WindowId>,
    tabs: Vec<TabId>,
    splits: Vec<SplitId>,
    panes: Vec<PaneId>,
    floats: Vec<FloatId>,
    groups: Vec<GroupId>,
}

impl Things {
    fn of(session: &Session) -> Self {
        let tabs: Vec<&Tab> = session.windows().iter().flat_map(|w| w.tabs()).collect();
        let mut nodes = vec![SplitId(0)];
        tabs.iter().flat_map(|t| trees(t)).for_each(|n| splits(n, &mut nodes));
        Self {
            windows: session.windows().iter().map(|w| w.id()).chain([WindowId(0)]).collect(),
            splits: nodes,
            groups: session.windows().iter().flat_map(|w| w.groups()).map(|g| g.id()).chain([GroupId(0)]).collect(),
            floats: tabs.iter().flat_map(|t| t.floats()).map(|f| f.id()).chain([FloatId(0)]).collect(),
            panes: session.panes().map(|(p, _)| p.id).chain([PaneId(0)]).collect(),
            tabs: tabs.iter().map(|t| t.id()).chain([TabId(0)]).collect(),
        }
    }

    fn part(&self, random: &mut Random) -> Part {
        match random.below(5) {
            0 => Part::Tab(random.pick(&self.tabs).unwrap()),
            1 => Part::Split(random.pick(&self.splits).unwrap()),
            _ => Part::Pane(random.pick(&self.panes).unwrap()),
        }
    }

    fn place(&self, random: &mut Random) -> Place {
        let side = Side::ALL[random.below(4)];
        match random.below(12) {
            0 => Place::NewWindow,
            10 | 11 if self.groups.len() > 1 => Place::Group(random.pick(&self.groups).unwrap(), random.below(4)),
            8 | 9 => Place::Over(random.pick(&self.tabs).unwrap(), room(random)),
            1 => Place::Bar(random.pick(&self.windows).unwrap(), random.below(5)),
            2 => Place::Edge(random.pick(&self.tabs).unwrap(), side),
            3 | 4 => Place::Swap(random.pick(&self.panes).unwrap()),
            _ => Place::Beside(random.pick(&self.panes).unwrap(), side),
        }
    }
}

fn room(random: &mut Random) -> Room {
    let mut share = || random.below(101) as f64 / 100.0;
    Room::new((share(), share()), (share(), share()))
}

fn frame(random: &mut Random) -> Frame {
    let extent = |random: &mut Random| match random.below(4) {
        0 => random.below(60) as u32,
        _ => 300 + random.below(4000) as u32,
    };
    let size = |random: &mut Random, limit| Size { width: random.below(limit) as u32, height: random.below(limit) as u32 };
    let area = Rect { x: random.below(50) as i32, y: random.below(50) as i32, width: extent(random), height: extent(random) };
    Frame { area, divider: random.below(5) as u32, smallest: size(random, 60), cell: size(random, 20), inset: size(random, 20) }
}

fn assert_tiles(layout: &Layout, area: Rect) {
    let rects: Vec<Rect> = layout.panes.iter().map(|p| p.1).chain(layout.dividers.iter().map(|d| d.rect)).collect();
    let covered: u64 = rects.iter().map(|r| u64::from(r.width) * u64::from(r.height)).sum();
    assert_eq!(covered, u64::from(area.width) * u64::from(area.height), "gap or overlap");
    for (i, a) in rects.iter().enumerate() {
        assert!(a.x >= area.x && a.y >= area.y && a.right() <= area.right() && a.bottom() <= area.bottom(), "outside");
        for b in &rects[i + 1..] {
            let apart = a.right() <= b.x || b.right() <= a.x || a.bottom() <= b.y || b.bottom() <= a.y;
            assert!(apart || a.width.min(a.height).min(b.width).min(b.height) == 0, "{a:?} overlaps {b:?}");
        }
    }
}

fn assert_normal(node: &Node, ids: &mut Vec<u64>) {
    match node {
        Node::Pane(pane) => ids.push(pane.id.0),
        Node::Split(split) => {
            ids.push(split.id().0);
            assert!(split.children().len() > 1, "a split of one");
            assert_eq!(split.children().map(|c| c.0).sum::<f64>(), 1.0);
            for (share, child) in split.children() {
                assert!(share > 0.0);
                assert!(!matches!(child, Node::Split(s) if s.axis() == split.axis()), "a split in a split along the same axis");
                assert_normal(child, ids);
            }
        }
    }
}

fn sorted<T: Ord + Copy>(items: impl IntoIterator<Item = T>) -> Vec<T> {
    let mut items: Vec<T> = items.into_iter().collect();
    items.sort_unstable();
    items
}

fn assert_sound(session: &Session) -> Vec<u64> {
    let mut ids = Vec::new();
    for window in session.windows() {
        ids.push(window.id().0);
        assert_eq!(sorted(window.recent().iter().copied()), sorted(window.tabs().iter().map(|t| t.id())), "tabs in order of use");
        assert_eq!(window.active().id(), window.recent()[0]);
        ids.extend(window.groups().iter().map(|g| g.id().0));
        // Each run of tabs of one group is the whole of it, so its members stand together, and
        // with the ids used once no group is empty or in two windows.
        let runs = window.tabs().chunk_by(|a, b| a.group() == b.group()).filter_map(|run| run[0].group());
        assert_eq!(runs.collect::<Vec<_>>(), window.groups().iter().map(|g| g.id()).collect::<Vec<_>>(), "groups and their members");
        assert!(window.shown().any(|t| t.id() == window.active().id()), "the active tab is folded away");
        let chosen: Vec<_> = window.chosen().collect();
        assert_eq!(window.has_choice(), !chosen.is_empty());
        assert!(chosen.is_empty() || chosen.len() > 1 && window.is_chosen(window.active().id()) && chosen.iter().all(|t| window.shows(t)), "a choice without the active tab, of one tab, or of what is not seen");
        for tab in window.tabs() {
            ids.push(tab.id().0);
            trees(tab).for_each(|n| assert_normal(n, &mut ids));
            ids.extend(tab.floats().iter().map(|f| f.id().0));
            assert_eq!(sorted(tab.recent().iter().copied()), sorted(tab.panes().iter().map(|p| p.id)), "panes in order of use");
            let hidden = |p: &PaneId| tab.float_of(*p).is_some_and(|f| f.is_hidden());
            assert!(!hidden(&tab.focused()) && tab.recent().is_sorted_by_key(hidden), "what is hidden comes last");
            assert!(!tab.is_zoomed() || tab.recent().len() > 1 || tab.float_of(tab.focused()).is_some());
        }
    }
    let ids = sorted(ids);
    assert!(ids.windows(2).all(|w| w[0] < w[1]) && ids.first() != Some(&0), "an id is used twice");
    ids
}

/// The arrangement without ids and sizes.
fn shape(node: &Node) -> String {
    match node {
        Node::Pane(pane) => pane.content.0.to_string(),
        Node::Split(split) => format!("{:?}({})", split.axis(), split.children().map(|(_, n)| shape(n)).collect::<Vec<_>>().join(" ")),
    }
}

fn homes(session: &Session) -> BTreeMap<Pane, (WindowId, TabId)> {
    session.panes().map(|(p, s)| (p, (s.window, s.tab))).collect()
}

/// What a change says must be the difference between before and after.
fn assert_reported(before: &Session, after: &Session, change: &Change) {
    let (old, new) = (homes(before), homes(after));
    assert_eq!(change.panes.opened, new.keys().filter(|p| !old.contains_key(p)).copied().collect::<Vec<_>>());
    assert_eq!(change.panes.closed, old.keys().filter(|p| !new.contains_key(p)).copied().collect::<Vec<_>>());
    let moved: Vec<_> = change.panes.moved.iter().map(|(p, from, to)| (*p, (from.window, from.tab), (to.window, to.tab))).collect();
    assert_eq!(moved, new.iter().filter_map(|(p, to)| old.get(p).filter(|from| *from != to).map(|from| (*p, *from, *to))).collect::<Vec<_>>());
    let tabs = |s: &Session| s.windows().iter().flat_map(|w| w.tabs()).map(|t| t.id()).collect::<BTreeSet<_>>();
    assert_eq!(change.tabs.opened, tabs(after).difference(&tabs(before)).copied().collect::<Vec<_>>());
    assert_eq!(change.tabs.closed, tabs(before).difference(&tabs(after)).copied().collect::<Vec<_>>());
    let groups = |s: &Session| s.windows().iter().flat_map(|w| w.groups().iter().map(|g| (g.id(), w.id()))).collect::<BTreeMap<_, _>>();
    let (old, new) = (groups(before), groups(after));
    assert_eq!(change.groups.opened, new.keys().filter(|g| !old.contains_key(g)).copied().collect::<Vec<_>>());
    assert_eq!(change.groups.closed, old.keys().filter(|g| !new.contains_key(g)).copied().collect::<Vec<_>>());
    let moved = new.iter().filter_map(|(g, to)| old.get(g).filter(|from| *from != to).map(|from| (*g, *from, *to)));
    assert_eq!(change.groups.moved, moved.collect::<Vec<_>>());
}

/// The groups without ids: the place of the window, how the group is, and the places of its tabs.
fn grouped(session: &Session) -> Vec<(usize, String, Vec<usize>)> {
    let of = |w: &Window, g: &Group| {
        let own = w.tabs().iter().enumerate().filter(|(_, t)| t.group() == Some(g.id())).map(|(at, _)| at);
        (format!("{} {:?} {}", g.name(), g.color(), g.is_folded()), own.collect())
    };
    let windows = session.windows().iter().enumerate();
    windows.flat_map(|(at, w)| w.groups().iter().map(move |g| of(w, g)).map(move |(how, own)| (at, how, own))).collect()
}

/// What is dropped on a bar is in the group that the place names, or in none.
fn assert_bar_says_in_or_out(session: &Session, things: &Things, random: &mut Random) -> bool {
    let window = &session.windows()[random.below(session.windows().len())];
    let area = Rect { x: 0, y: 0, width: 200, height: 300 };
    let rows: Vec<_> = window.rows().enumerate().map(|(at, row)| (row, Rect { y: at as i32 * 20, height: 20, ..area })).collect();
    let bar = Bar { window: window.id(), area, along: Axis::Column, rows: &rows };
    let y = random.below(300) as i32;
    let mut after = session.clone();
    if random.below(3) == 0 {
        let group = random.pick(&things.groups).unwrap();
        let Some(target) = session.target_in_bar(Carried::Group(group), &bar, 9, y) else { return false };
        let count = |s: &Session| s.home_of(group).unwrap().members(group).len();
        assert!(matches!(after.move_group(group, target.place), Ok(_) | Err(Refusal::AlreadyThere)));
        assert_eq!((count(&after), after.home_of(group).unwrap().id()), (count(session), window.id()));
    } else {
        let tab = random.pick(&things.tabs).unwrap();
        let Some(target) = session.target_in_bar(Carried::Part(Part::Tab(tab)), &bar, 9, y) else { return false };
        assert!(matches!(after.rearrange(Part::Tab(tab), target.place), Ok(_) | Err(Refusal::AlreadyThere)));
        let meant = if let Place::Group(group, _) = target.place { Some(group) } else { None };
        assert_eq!(after.tab(tab).unwrap().group(), meant);
    }
    assert_sound(&after);
    true
}

/// A pane taken out into a window and put back beside its old neighbour leaves
/// the arrangement as it was.
fn assert_there_and_back(session: &Session, random: &mut Random) -> bool {
    let mut found = Vec::new();
    fn pairs(node: &Node, found: &mut Vec<(PaneId, PaneId, Side)>) {
        let Node::Split(split) = node else { return };
        let children: Vec<_> = split.children().map(|c| c.1).collect();
        let (before, after) = if split.axis() == Axis::Row { (Side::Left, Side::Right) } else { (Side::Top, Side::Bottom) };
        for pair in children.windows(2) {
            if let [Node::Pane(a), Node::Pane(b)] = pair {
                found.extend([(a.id, b.id, before), (b.id, a.id, after)]);
            }
        }
        children.iter().for_each(|n| pairs(n, found));
    }
    session.windows().iter().flat_map(|w| w.tabs()).flat_map(trees).for_each(|n| pairs(n, &mut found));
    let Some((pane, neighbour, side)) = random.pick(&found) else { return false };
    let tab = session.spot(pane).unwrap().tab;
    let mut copy = session.clone();
    assert_eq!(copy.state(), session.state());
    assert_eq!(copy.rearrange(Part::Pane(pane), Place::Beside(neighbour, side)), Err(Refusal::AlreadyThere));
    copy.rearrange(Part::Pane(pane), Place::NewWindow).unwrap();
    copy.rearrange(Part::Pane(pane), Place::Beside(neighbour, side)).unwrap();
    let shapes = |s: &Session| sorted(trees(s.tab(tab).unwrap()).map(shape).collect::<Vec<_>>().iter().map(String::as_str)).join(" and ");
    assert_eq!(shapes(&copy), shapes(session));
    true
}

/// What is outlined under a pointer is what a drop there produces.
fn assert_outline_is_true(session: &Session, things: &Things, random: &mut Random) -> bool {
    let window = &session.windows()[random.below(session.windows().len())];
    let bar = Rect { x: 0, y: 0, width: 1500, height: 30 };
    let tabs: Vec<Rect> = (0..window.tabs().len()).map(|i| Rect { x: i as i32 * 100, width: 100, ..bar }).collect();
    let one = Size { width: 1, height: 1 };
    let frame = Frame { area: Rect { x: 0, y: 30, width: 1500, height: 900 }, divider: 2, smallest: one, cell: one, inset: Size::default() };
    let view = View { window: window.id(), bar, along: Axis::Row, tabs: &tabs, frame };
    let part = things.part(random);
    let (x, y) = (random.below(1500) as i32, random.below(930) as i32);
    let Some(target) = session.target(part, &view, x, y) else { return false };
    let mut after = session.clone();
    match after.rearrange(part, target.place) {
        Ok(_) => {}
        Err(why) => assert_eq!((why, &after), (Refusal::AlreadyThere, session)),
    }
    if y < 30 {
        return true;
    }
    let panes: Vec<PaneId> = match part {
        Part::Pane(id) => vec![id],
        Part::Split(id) => {
            let mut all = session.windows().iter().flat_map(|w| w.tabs()).flat_map(trees);
            all.find_map(|n| n.split(id)).unwrap().children().flat_map(|(_, n)| n.panes()).map(|p| p.id).collect()
        }
        // What floats over a tab goes on floating.
        Part::Tab(id) => session.tab(id).unwrap().root().panes().iter().map(|p| p.id).collect(),
    };
    let layout = after.tab(after.spot(panes[0]).unwrap().tab).unwrap().layout(&frame);
    assert_eq!(layout.around(|p| panes.contains(&p)), Some(target.outline));
    true
}

fn child_of(tab: &Tab, id: DividerId, pane: PaneId) -> bool {
    let split = trees(tab).find_map(|n| n.split(id.split)).unwrap();
    split.children().skip(id.after).take(2).any(|(_, n)| n.has_pane(pane))
}

#[test]
fn everything_holds_through_random_histories() {
    let (mut done, mut refused, mut returned, mut outlined, mut dragged) = (0, 0, 0, 0, 0);
    let (mut reopened, mut hidden) = (0, 0);
    let (mut made, mut carried, mut dropped) = (0, 0, 0);
    for seed in 1..=HISTORIES {
        let mut random = Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut session = Session::default();
        let mut contents = 0;
        let mut states = BTreeMap::new();
        let mut gone: BTreeSet<u64> = BTreeSet::new();
        let mut shut: Vec<Closed> = Vec::new();
        for _ in 0..STEPS {
            let before = session.clone();
            let things = Things::of(&session);
            // Growth and closing balance out at a few dozen panes.
            let crowded = things.panes.len() > 40;
            let mut fresh = || {
                contents += 1;
                ContentId(contents)
            };
            // Groups come on top, so that all else stays in balance.
            let step = if random.below(6) == 0 { 26 + random.below(12) } else { random.below(26) };
            let result: Result<Option<Change>, Refusal> = match step {
                0..=5 if !crowded => session.open(fresh(), things.place(&mut random)).map(|r| Some(r.1)),
                6 if !crowded => {
                    let over = SavedNode::Pane(fresh());
                    let mut child = |weight| SavedChild { weight, node: SavedNode::Pane(fresh()) };
                    let inner = SavedChild { weight: 0.3, node: SavedNode::Row(vec![child(1.0), child(7.5)]) };
                    let axis = if random.below(2) == 0 { SavedNode::Row } else { SavedNode::Column };
                    let tab = SavedTab { floats: vec![SavedFloat { root: over, width: 0.5, height: 0.25, x: 1.0, y: 0.125, hidden: true, zoomed: false, name: None }], root: axis(vec![child(2.0), inner]), recent: vec![2], zoomed: random.below(2) == 0, name: None, names: vec![] };
                    session.open_saved(tab, things.place(&mut random)).map(Some)
                }
                0..=2 => session.take_out(things.part(&mut random)).map(|(closed, change)| {
                    shut.push(closed);
                    Some(change)
                }),
                3 if crowded => session.take_out_window(random.pick(&things.windows).unwrap()).map(|(closed, change)| {
                    shut.push(closed);
                    Some(change)
                }),
                20 if !shut.is_empty() => {
                    // Only here do ids come back.
                    let back = shut.swap_remove(random.below(shut.len()));
                    session.bring_back(back).inspect(|_| {
                        reopened += 1;
                        assert_sound(&session).iter().for_each(|id| { gone.remove(id); });
                    }).map(Some)
                }
                21 | 22 => session.hide(random.pick(&things.floats).unwrap()).map(|()| {
                    hidden += 1;
                    None
                }),
                23 | 24 => {
                    let (id, frame) = (random.pick(&things.floats).unwrap(), frame(&mut random));
                    let (x, y) = (random.below(4500) as i32 - 200, random.below(4500) as i32 - 200);
                    if random.below(2) == 0 { session.move_float(id, (x, y), &frame) } else { session.stretch_float(id, Side::ALL[random.below(4)], x, &frame) }.map(|()| None)
                }
                25 => session.name_float(random.pick(&things.floats).unwrap(), Some("scratch".into())).map(|()| None),
                26 | 27 => {
                    // Mostly of one window, as others are refused.
                    let window = random.pick(&things.windows).and_then(|w| session.window(w));
                    let own: Vec<_> = window.map_or_else(|| things.tabs.clone(), |w| w.tabs().iter().map(|t| t.id()).collect());
                    let tabs: Vec<_> = (0..random.below(4)).filter_map(|_| random.pick(&own)).collect();
                    let active = window.map(|w| (w.id(), w.active().id()));
                    session.make_group(&tabs, step.to_string(), None).map(|(id, change)| {
                        made += 1;
                        assert!(session.home_of(id).unwrap().members(id).iter().all(|t| tabs.contains(&t.id())));
                        assert!(active.is_none_or(|(w, t)| session.window(w).unwrap().active().id() == t));
                        Some(change)
                    })
                }
                28 => session.add_to_group(&[random.pick(&things.tabs).unwrap()], random.pick(&things.groups).unwrap()).map(Some),
                29 => session.leave_group(&[random.pick(&things.tabs).unwrap()]).map(Some),
                34 => session.choose(random.pick(&things.tabs).unwrap()).map(|()| None),
                35 => session.choose_through(random.pick(&things.tabs).unwrap()).map(|()| None),
                36 | 37 => {
                    let held = session.windows().iter().find(|w| w.has_choice()).map_or_else(|| random.pick(&things.tabs).unwrap(), |w| w.active().id());
                    let tabs = session.held_with(held);
                    let order = |s: &Session| s.windows().iter().flat_map(|w| w.tabs()).map(|t| t.id()).filter(|t| tabs.contains(t)).collect::<Vec<_>>();
                    let place = match random.below(4) {
                        0 => Place::NewWindow,
                        1 => Place::Group(random.pick(&things.groups).unwrap(), random.below(4)),
                        _ => Place::Bar(random.pick(&things.windows).unwrap(), random.below(6)),
                    };
                    session.move_tabs(&tabs, place).map(|change| {
                        assert_eq!(order(&session), tabs, "tabs that move together keep their order");
                        let seen = session.windows().iter().flat_map(|w| w.shown()).filter(|t| tabs.contains(&t.id())).count() == tabs.len();
                        assert!(!seen || session.held_with(held) == tabs, "and stay chosen");
                        Some(change)
                    })
                }
                30 => {
                    let id = random.pick(&things.groups).unwrap();
                    match random.below(3) {
                        0 => session.name_group(id, contents.to_string()).map(|()| None),
                        1 => session.color_group(id, Some("red".into())).map(|()| None),
                        _ => session.dissolve_group(id).map(Some),
                    }
                }
                31 => session.fold_group(random.pick(&things.groups).unwrap(), random.below(3) > 0).map(|()| None),
                32 | 33 => {
                    let place = match random.below(8) {
                        0 => things.place(&mut random),
                        1 => Place::NewWindow,
                        _ => {
                            let window = session.windows().get(random.below(session.windows().len()));
                            window.map_or(Place::NewWindow, |w| Place::Bar(w.id(), random.below(w.tabs().len() + 1)))
                        }
                    };
                    session.move_group(random.pick(&things.groups).unwrap(), place).map(|change| {
                        carried += 1;
                        Some(change)
                    })
                }
                7 => session.close(Part::Pane(random.pick(&things.panes).unwrap())).map(Some),
                8 => session.focus_pane(random.pick(&things.panes).unwrap()).map(|()| None),
                9 => session.toggle_zoom(random.pick(&things.tabs).unwrap()).map(|_| None),
                10 => session.equalise(things.part(&mut random)).map(|()| None),
                11 => session.nudge(random.pick(&things.panes).unwrap(), Side::ALL[random.below(4)], random.below(300) as u32, &frame(&mut random)).map(|()| None),
                12 | 13 => {
                    let id = DividerId { split: random.pick(&things.splits).unwrap(), after: random.below(3) };
                    let frame = frame(&mut random);
                    let result = session.move_divider(id, random.below(4500) as i32 - 200, &frame);
                    if result.is_ok() {
                        let tab = |s: &Session| s.windows().iter().flat_map(|w| w.tabs()).find(|t| trees(t).any(|n| n.split(id.split).is_some())).unwrap().clone();
                        let (old, new) = (tab(&before), tab(&session));
                        for (a, b) in old.layout(&frame).shown().zip(new.layout(&frame).shown()) {
                            assert!(a == b || child_of(&new, id, a.0), "a divider moved more than its neighbours");
                        }
                        dragged += 1;
                    }
                    if random.below(2) == 0 { result.and_then(|()| session.even_out(id)) } else { result }.map(|()| None).or_else(|why| {
                        // The first of the two may have worked.
                        if session == before { Err(why) } else { Ok(None) }
                    })
                }
                _ => session.rearrange(things.part(&mut random), things.place(&mut random)).map(Some),
            };
            assert!(session == before || session.state() != before.state(), "a change that the number does not show");
            assert!(states.insert(session.state(), session.clone()).is_none_or(|was| was == session), "one number for two sessions");
            if step == 8 && result.is_ok() {
                let others = |s: &Session| s.windows().iter().filter(|w| w.id() != session.windows()[0].id()).cloned().collect::<Vec<_>>();
                assert!(others(&before).iter().all(|w| others(&session).contains(w)), "choosing a pane changed another window");
            }
            match &result {
                Ok(change) => {
                    done += 1;
                    if let Some(change) = change {
                        assert_reported(&before, &session, change);
                    } else {
                        assert_eq!(homes(&before), homes(&session));
                    }
                }
                Err(_) => {
                    refused += 1;
                    assert_eq!(session, before, "a refusal changed something");
                }
            }
            let (old, live) = (assert_sound(&before), assert_sound(&session));
            assert!(live.iter().all(|id| !gone.contains(id)), "an id came back");
            gone.extend(old.iter().filter(|id| live.binary_search(id).is_err()));

            let saved = SavedSession::from(&session);
            let text = serde_json::to_string(&saved.clone().map(|c| c.0)).unwrap();
            let read = serde_json::from_str::<SavedSession<u64>>(&text).unwrap().map(ContentId);
            let mut restored = Session::try_from(read).unwrap();
            let groups = serde_json::to_string(&session.saved_groups().into_iter().map(|(c, g)| (c.0, g)).collect::<Vec<_>>()).unwrap();
            let groups: Vec<(u64, SavedGroup)> = serde_json::from_str(&groups).unwrap();
            restored.regroup(&groups.into_iter().map(|(c, g)| (ContentId(c), g)).collect::<Vec<_>>()).unwrap();
            assert_eq!(grouped(&restored), grouped(&session));
            assert_sound(&restored);
            assert_eq!(SavedSession::from(&restored), saved);

            if session.windows().is_empty() {
                continue;
            }
            let frame = frame(&mut random);
            for tab in session.windows().iter().flat_map(|w| w.tabs()) {
                assert_tiles(&Layout::new(tab.root(), &frame), frame.area);
                let layout = tab.layout(&frame);
                assert!(layout.pane(tab.focused()).is_some(), "the keyboard goes to what is not on show");
                for float in &layout.floats {
                    let (r, all) = (float.rect, frame.area);
                    assert!(r.x >= all.x && r.y >= all.y && r.right() <= all.right() && r.bottom() <= all.bottom(), "a float is outside");
                    let edge = frame.divider as i32;
                    let within = Rect { x: r.x + edge, y: r.y + edge, width: r.width.saturating_sub(2 * frame.divider), height: r.height.saturating_sub(2 * frame.divider) };
                    assert_tiles(&float.layout, within);
                }
                let roomy = Frame { area: Rect { width: 100_000, height: 100_000, ..frame.area }, ..frame };
                let layout = Layout::new(tab.root(), &roomy);
                assert!(layout.panes.iter().all(|p| p.1.width >= frame.smallest.width && p.1.height >= frame.smallest.height));
            }
            returned += usize::from(assert_there_and_back(&session, &mut random));
            outlined += usize::from(assert_outline_is_true(&session, &Things::of(&session), &mut random));
            dropped += usize::from(assert_bar_says_in_or_out(&session, &Things::of(&session), &mut random));
        }
    }
    println!("{made} groups made, {carried} moved, {dropped} drops on a bar");
    assert!(made > 1_000 && carried > 500 && dropped > 20_000);
    println!("{done} done, {refused} refused, {returned} there and back, {outlined} outlines, {dragged} dividers, {reopened} brought back, {hidden} hidden");
    assert!(done > 20_000 && refused > 5_000 && returned > 20_000 && outlined > 20_000 && dragged > 2_000 && reopened > 500 && hidden > 1_000);
}
