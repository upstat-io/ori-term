//! Windows whose programs run on without them: leaving one so, seeing which there are, and
//! having one back.

use super::{Kept, Was, with_all};
use crate::app::App;
use crate::commands::{Declared, Outcome, act};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_mux::{SavedChild, SavedFloat, SavedNode, SavedSession, SavedTab, SavedWindow, WindowId};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use winit::event_loop::ActiveEventLoop;

/// What was left together, by the number of its first program.
struct Left {
    number: u64,
    kept: Kept,
}

impl Left {
    fn new(kept: Kept) -> Option<Self> {
        Some(Self { number: *kept.shells().first()?, kept })
    }

    fn panes(&self) -> Vec<Was> {
        let mut all = Vec::new();
        self.kept.session.clone().map(|was| all.push(was));
        all
    }

    /// What ran in each when it was left, by the best name that is known.
    fn names(&self) -> Vec<String> {
        let name = |was: Was| [was.command, was.title].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| "a shell".into());
        self.panes().into_iter().map(name).collect()
    }

    fn folder(&self) -> Option<PathBuf> {
        self.panes().into_iter().find_map(|was| was.directory)
    }

    fn tabs(&self) -> usize {
        self.kept.session.windows.iter().map(|w| w.tabs.len()).sum()
    }
}

/// Everything that runs without a window: what was left together stays so, and what nobody
/// wrote down comes by itself.
fn sorted(kept: Vec<Kept>, left: &[u64]) -> Vec<Left> {
    let mut rest = left.to_vec();
    let mut all: Vec<Left> = Vec::new();
    for kept in kept {
        let mut own: Vec<u64> = kept.shells().into_iter().filter(|s| rest.contains(s)).collect();
        // What was closed there goes along, and can be brought back there. Without a window it is
        // for itself, so that no program runs unseen for ever.
        if !own.is_empty() {
            own.extend(kept.shut_shells().into_iter().filter(|s| rest.contains(s)));
        }
        rest.retain(|s| !own.contains(s));
        all.extend(with_all(Some(kept), &own).and_then(Left::new));
    }
    all.extend(rest.iter().filter_map(|s| with_all(None, &[*s]).and_then(Left::new)));
    all.sort_by_key(|l| l.number);
    all
}

/// The first pane of a tab, which has what belongs to all of it.
fn first(node: &mut SavedNode<Was>) -> Option<&mut Was> {
    match node {
        SavedNode::Pane(was) => Some(was),
        SavedNode::Row(children) | SavedNode::Column(children) => first(&mut children.first_mut()?.node),
    }
}

/// Only the panes that `only` has something for. What was used last is not known any more.
/// The colours, the title formats and the group of a tab go to the first pane that is left.
pub fn thinned(session: SavedSession<Was>, only: &mut dyn FnMut(Was) -> Option<Was>) -> SavedSession<Was> {
    fn node(of: SavedNode<Was>, only: &mut dyn FnMut(Was) -> Option<Was>) -> Option<SavedNode<Was>> {
        let mut all = |children: Vec<SavedChild<Was>>| -> Option<Vec<_>> {
            let left: Vec<_> = children.into_iter().filter_map(|c| Some(SavedChild { weight: c.weight, node: node(c.node, only)? })).collect();
            (!left.is_empty()).then_some(left)
        };
        Some(match of {
            SavedNode::Pane(was) => SavedNode::Pane(only(was)?),
            SavedNode::Row(children) => SavedNode::Row(all(children)?),
            SavedNode::Column(children) => SavedNode::Column(all(children)?),
        })
    }
    let mut tab = |mut tab: SavedTab<Was>| {
        let (colors, formats, group) = first(&mut tab.root).map(|was| (was.take_colors(), was.take_formats(), was.group.take())).unwrap_or_default();
        let root = node(tab.root, only);
        let mut floats: Vec<_> = tab.floats.into_iter().filter_map(|f| Some(SavedFloat { root: node(f.root.clone(), only)?, ..f })).collect();
        // What floated over nothing takes the place.
        let mut root = root.or_else(|| (!floats.is_empty()).then(|| floats.remove(0).root))?;
        let was = first(&mut root)?;
        *was = Was { group, ..std::mem::take(was) }.wearing(colors).called_by(&formats);
        Some(SavedTab { root, floats, recent: vec![], zoomed: false, name: tab.name, names: vec![] })
    };
    let windows = session.windows.into_iter().map(|w| SavedWindow { tabs: w.tabs.into_iter().filter_map(&mut tab).collect(), recent: vec![] });
    SavedSession { windows: windows.filter(|w| !w.tabs.is_empty()).collect() }
}

/// The most that is taken over from another machine at once.
const MOST: usize = 256;

/// What runs without a window on another machine. It says so itself and is not to be trusted:
/// it names no file, profile or command of this machine, and every pane has a program there.
fn from_there(host: &str, shells: &[u64], kept: &[String]) -> Vec<Left> {
    let shells = &shells[..shells.len().min(MOST)];
    let plain = |text: String| text.chars().filter(|c| !c.is_control()).take(200).collect::<String>();
    let mut known = Vec::new();
    let mut with = |was: Was| {
        let shell = was.shell.filter(|s| was.host.is_none() && shells.contains(s) && !known.contains(s))?;
        known.push(shell);
        Some(Was { shell: Some(shell), tmux: was.tmux, directory: was.directory, title: plain(was.title), command: plain(was.command), ..Was::default() })
    };
    let windows = kept.iter().filter_map(|text| serde_json::from_str::<Kept>(text).ok());
    let windows = windows.map(|kept| {
        let mut session = thinned(kept.session, &mut with);
        session.windows.iter_mut().flat_map(|w| &mut w.tabs).for_each(|t| t.name = t.name.take().map(plain));
        Kept { ended: None, session, looks: vec![], shut: vec![] }
    });
    let mut all = sorted(windows.filter(|k| !k.session.windows.is_empty()).collect(), shells);
    for left in &mut all {
        let session = std::mem::replace(&mut left.kept.session, SavedSession { windows: vec![] });
        left.kept.session = session.map(|was| Was { host: Some(host.into()), ..was });
    }
    all
}

impl Kept {
    /// The part of it that is on another machine, as that one would write it down.
    pub fn seen_from(&self, host: &str) -> Option<Self> {
        let mut own = |was: Was| (was.host.as_deref() == Some(host)).then_some(Was { host: None, text: None, ..was });
        let session = thinned(self.session.clone(), &mut own);
        (!session.windows.is_empty()).then(|| Self { ended: None, session, looks: vec![], shut: vec![] })
    }
}

impl App {
    /// Whether anything in a window can run on without it.
    pub fn can_leave(&self, window: WindowId) -> bool {
        let mut panes = self.session.panes().filter(|(_, s)| s.window == window);
        panes.any(|(p, _)| self.can_go_on(p.content))
    }

    /// Closes a window, and what runs in it goes on.
    pub fn leave_window(&mut self, event_loop: &ActiveEventLoop, id: WindowId) -> Result<()> {
        self.leave_tmux_of(id);
        if self.session.window(id).is_none() {
            // It had nothing else.
            self.settle(event_loop);
            return Ok(());
        }
        if !self.can_leave(id) {
            bail!("None of the programs in this window can keep running after the window closes");
        }
        self.closes_running(self.shut.quits);
        let mut kept = self.kept_of(|w| w == id);
        // Its text goes with the programs, and is as new as they are.
        kept.session = kept.session.map(|was| Was { text: None, ..was });
        let text = serde_json::to_string(&kept)?;
        self.let_go_of_hidden(id);
        let (closed, _) = self.session.take_out_window(id)?;
        // The programs of each machine, and what it is to know of them.
        let mut left: HashMap<Option<String>, Vec<u64>> = HashMap::new();
        for pane in closed.panes() {
            let Some(console) = self.consoles.remove(&pane.content) else { continue };
            if let Some(number) = console.pane.number().filter(|_| console.pane.leave()) {
                self.edited.let_go(pane.content);
                left.entry(self.hosts.of(pane.content).map(String::from)).or_default().push(number);
            }
        }
        for (host, numbers) in left {
            match host {
                None => self.host.set_down(&text, &numbers),
                Some(name) => {
                    let seen = kept.seen_from(&name).and_then(|k| serde_json::to_string(&k).ok()).unwrap_or_default();
                    self.hosts.set_down(&name, &seen, &numbers);
                }
            }
        }
        self.settle(event_loop);
        Ok(())
    }

    /// Closes for good what else showed the programs of a window that is left, if that was closed
    /// and only waits to be brought back. It would end them once its time is over.
    fn let_go_of_hidden(&mut self, window: WindowId) {
        let here = |c| self.session.showing(c).is_some_and(|(_, spot)| spot.window == window);
        let leaves = self.session.panes().filter(|(p, s)| s.window == window && !self.is_shown_beside(p.content, here));
        let numbers: Vec<_> = leaves.filter_map(|(p, _)| self.consoles.get(&p.content)?.pane.number()).collect();
        let hidden: Vec<_> = self.shut.alive().filter(|c| self.hosts.of(*c).is_none() && self.consoles.get(c).and_then(|c| c.pane.number()).is_some_and(|n| numbers.contains(&n))).collect();
        hidden.iter().for_each(|c| drop(self.consoles.remove(c)));
    }

    fn all_left(&self) -> Result<Vec<Left>> {
        let left = self.host.left();
        if left.is_empty() {
            if self.host.is_silent() {
                bail!("Cannot list background sessions: the background session service is not responding. Some may still be running.");
            }
            return Ok(Vec::new());
        }
        Ok(sorted(self.host.kept().iter().filter_map(|text| serde_json::from_slice(text.as_bytes()).ok()).collect(), &left))
    }

    fn choose_left(&mut self, at: usize, all: &[Left], host: Option<&str>) {
        let one = |left: &Left| {
            let folder = left.folder().map_or(String::new(), |f| f.display().to_string());
            let detail = match left.tabs() {
                0 | 1 => folder,
                tabs => format!("{tabs} tabs  {folder}"),
            };
            let given = Values::from_iter([("number".to_string(), json!(left.number)), ("host".to_string(), json!(host))]);
            Item { title: left.names().join(", "), detail, keys: String::new(), also: String::new(), choice: Choice::Sure("window.take".into(), given) }
        };
        self.open_overlay(at, Open::list(Picker::new("Reopen background session", all.iter().map(one).collect())), None);
    }

    /// Another machine told what runs there without a window.
    pub fn take_from(&mut self, event_loop: &ActiveEventLoop, host: &str, window: WindowId, number: Option<u64>, shells: &[u64], kept: &[String]) -> Result<()> {
        let at = self.windows.iter().position(|w| w.id == window).unwrap_or(0);
        self.take_left(event_loop, at, from_there(host, shells, kept), number, Some(host)).map(drop)
    }

    fn take_left(&mut self, event_loop: &ActiveEventLoop, at: usize, mut all: Vec<Left>, number: Option<u64>, host: Option<&str>) -> Result<Outcome> {
        let which = match number {
            Some(number) => all.iter().position(|l| l.number == number).with_context(|| match host {
                Some(host) => format!("There is no background session {number} on remote host {host}"),
                None => format!("There is no background session {number}"),
            })?,
            None if all.is_empty() => match host {
                Some(host) => bail!("There are no background sessions on remote host {host}"),
                None => bail!("There are no background sessions"),
            },
            None if all.len() > 1 => {
                self.choose_left(at, &all, host);
                return Ok(Outcome::DONE);
            }
            None => 0,
        };
        let new = self.take_up(event_loop, all.swap_remove(which).kept)?;
        Ok(json!(new.iter().map(|w| w.0).collect::<Vec<_>>()).into())
    }
}

pub fn commands() -> Vec<Declared> {
    let all = Schema::default().with_default("all", Kind::Bool, false, "Include all windows instead of only the current one.");
    let which = Schema::default().with_default("number", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "Number from `window.left`. If omitted and more than one exists, asks you to pick.").with_default("host", Kind::Text.optional(), Value::Null, "Remote host to search. If omitted, searches this computer.");
    vec![
        act("window.leave", "Send window to background session", "Windows", Effect::Risks, all, |app, event_loop, at, given| {
            let own = app.windows[at].id;
            let windows: Vec<_> = app.session.windows().iter().map(|w| w.id()).filter(|w| *w == own || given["all"] == json!(true)).collect();
            // A hidden quick terminal goes along, and is not to ask on the way.
            app.shut.quits = given["all"] == json!(true);
            let done = windows.into_iter().try_for_each(|window| {
                // Where nothing can run on there is nothing to lose but a window that waits.
                if window == own || app.can_leave(window) { app.leave_window(event_loop, window) } else { app.shut_window(event_loop, window) }
            });
            app.shut.quits = false;
            done.map(|()| Outcome::DONE)
        }),
        act("window.take", "Reopen background session", "Windows", Effect::Risks, which, |app, event_loop, at, given| {
            let number = given["number"].as_u64();
            let Some(host) = given["host"].as_str().filter(|h| !h.is_empty()) else {
                let all = app.all_left()?;
                return app.take_left(event_loop, at, all, number, None);
            };
            let window = app.windows[at].id;
            app.hosts.list(host, window, number, &app.settings.now.ssh, &app.proxy)?;
            Ok(Outcome::DONE)
        }).needs(&[Right::Processes]),
        act("window.left", "Lists running background sessions", "Windows", Effect::Reads, Schema::default(), |app, _, _, _| {
            let one = |l: &Left| json!({ "number": l.number, "tabs": l.tabs(), "programs": l.names(), "directory": l.folder().as_deref().map(Path::to_string_lossy) });
            Ok(app.all_left()?.iter().map(one).collect::<Value>().into())
        }).unlisted(),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::KeptShut;
    use super::*;
    use ori_mux::SavedGroup;

    fn window(shells: &[Option<u64>]) -> Kept {
        let tab = |shell: &Option<u64>| SavedTab { root: SavedNode::Pane(Was { shell: *shell, command: shell.map_or(String::new(), |s| format!("job {s}")), ..Was::default() }), floats: vec![], recent: vec![], zoomed: false, name: None, names: vec![] };
        Kept { ended: None, session: SavedSession { windows: vec![SavedWindow { tabs: shells.iter().map(tab).collect(), recent: vec![] }] }, looks: vec![], shut: vec![] }
    }

    #[test]
    fn what_was_left_together_stays_together_and_nothing_is_lost_or_told_twice() {
        // Of the first window one has ended meanwhile, and two windows wrote down the same.
        let all = sorted(vec![window(&[Some(4), Some(5), None]), window(&[Some(7), Some(4)]), window(&[Some(9)])], &[2, 4, 7]);
        let told: Vec<_> = all.iter().map(|l| (l.number, l.kept.shells(), l.tabs())).collect();
        assert_eq!(told, [(2, vec![2], 1), (4, vec![4], 3), (7, vec![7], 2)]);
        assert_eq!(all[0].names(), ["a shell"]);
        assert_eq!(all[1].names()[0], "job 4");
        assert!(sorted(vec![window(&[Some(1)])], &[]).is_empty());

        // What was closed goes along with its window, and stands for itself if that has nothing.
        let shut = |shells: &[Option<u64>]| KeptShut { window: false, session: window(shells).session };
        let with = |open, closed| Kept { shut: vec![shut(&[Some(closed)])], ..window(&[Some(open)]) };
        let all = sorted(vec![with(4, 5), with(6, 7)], &[4, 5, 7]);
        let told: Vec<_> = all.iter().map(|l| (l.number, l.tabs(), l.kept.shut_shells())).collect();
        assert_eq!(told, [(4, 1, vec![5]), (7, 1, vec![])]);
    }

    #[test]
    fn a_tab_keeps_its_group_colours_and_title_format_without_the_pane_that_they_were_written_with() {
        let group = SavedGroup { id: 3, name: "work".into(), color: Some("red".into()), folded: true };
        let ground = |group: Option<&SavedGroup>| group.map(|_| "blue".to_string());
        let title = |group: Option<&SavedGroup>| group.map(|_| "%d : %n".to_string());
        let pane = |shell, group: Option<&SavedGroup>| SavedChild { weight: 1.0, node: SavedNode::Pane(Was { shell: Some(shell), group: group.cloned(), tab_background: ground(group), tab_title: title(group), ..Was::default() }) };
        let mut kept = window(&[Some(1), Some(4)]);
        kept.session.windows[0].tabs[0].root = SavedNode::Row(vec![pane(1, Some(&group)), pane(2, None), pane(3, None)]);
        let groups = |session: &SavedSession<Was>| {
            assert!(session.contents().iter().all(|was| was.tab_background == ground(was.group.as_ref()) && was.tab_title == title(was.group.as_ref())));
            session.contents().into_iter().map(|was| (was.shell, was.group.clone())).collect::<Vec<_>>()
        };
        let known = [(Some(2), Some(group.clone())), (Some(3), None), (Some(4), None)];
        assert_eq!(groups(&kept.clone().only_with(&[2, 3, 4]).session), known);
        // One from another machine as well, whose panes are told anew.
        let far = from_there("far", &[2, 3, 4], &[serde_json::to_string(&kept).unwrap()]);
        assert_eq!(groups(&far[0].kept.session), known);
    }

    #[test]
    fn another_machine_is_told_of_its_own_panes_and_believed_no_more_than_that() {
        let pane = |shell, host: Option<&str>| SavedNode::Pane(Was { shell: Some(shell), host: host.map(String::from), ..Was::default() });
        let split = |all: Vec<SavedNode<Was>>| SavedNode::Row(all.into_iter().map(|node| SavedChild { weight: 1.0, node }).collect());
        let mut kept = window(&[Some(1)]);
        kept.session.windows[0].tabs[0].root = split(vec![pane(1, None), pane(7, Some("far")), split(vec![pane(3, Some("other"))])]);
        let told = kept.seen_from("far").unwrap();
        assert_eq!(told.shells(), [7]);
        assert!(window(&[Some(1)]).seen_from("far").is_none());

        let mut hostile = window(&[Some(7), Some(7), Some(8), None]);
        hostile.session = hostile.session.map(|was| Was { title: "a\x1b]0;b".into(), text: Some("/etc/passwd".into()), run: true, profile: Some("work".into()), ..was });
        let all = from_there("far", &[7, 9], &[serde_json::to_string(&hostile).unwrap(), "{".into()]);
        assert_eq!(all.iter().map(|l| (l.number, l.panes().len())).collect::<Vec<_>>(), [(7, 1), (9, 1)]);
        let was = all[0].panes().remove(0);
        assert_eq!(was, Was { shell: Some(7), host: Some("far".into()), title: "a]0;b".into(), command: "job 7".into(), ..Was::default() });
    }
}
