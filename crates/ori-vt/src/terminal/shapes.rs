//! The shape of the pointer that a program asks for over its text: OSC 22, with kitty's
//! stack and questions.

/// Shapes that are remembered. The oldest goes for a new one.
const MOST: usize = 16;

/// The names of CSS, which every system has pictures for.
const NAMES: [&str; 30] = [
    "alias", "cell", "copy", "crosshair", "default", "e-resize", "ew-resize", "grab", "grabbing", "help", "move", "n-resize", "ne-resize", "nesw-resize", "no-drop", "not-allowed", "ns-resize",
    "nw-resize", "nwse-resize", "pointer", "progress", "s-resize", "se-resize", "sw-resize", "text", "vertical-text", "w-resize", "wait", "zoom-in", "zoom-out",
];

/// What xterm and those after it called some of them, by the pictures of X11.
const OLD: [(&str, &str); 12] = [
    ("left_ptr", "default"), ("arrow", "default"), ("xterm", "text"), ("hand", "pointer"), ("hand1", "pointer"), ("hand2", "pointer"), ("watch", "wait"), ("question_arrow", "help"), ("fleur", "move"),
    ("sb_h_double_arrow", "ew-resize"), ("sb_v_double_arrow", "ns-resize"), ("cross", "crosshair"),
];

fn known(name: &str) -> Option<&'static str> {
    let name = OLD.iter().find(|o| o.0 == name).map_or(name, |o| o.1);
    NAMES.iter().find(|n| **n == name).copied()
}

/// Those of one screen. The last is on show.
#[derive(Debug, Clone, Default)]
pub(super) struct Shapes(Vec<&'static str>);

impl Shapes {
    pub(super) fn current(&self) -> Option<&'static str> {
        self.0.last().copied()
    }

    fn push(&mut self, name: &str) {
        let Some(name) = known(name) else { return };
        if self.0.len() == MOST {
            self.0.remove(0);
        }
        self.0.push(name);
    }

    /// Does what follows `22;`, and gives what has to be answered.
    pub(super) fn command(&mut self, text: &str) -> Option<String> {
        if let Some(names) = text.strip_prefix('>') {
            names.split(',').for_each(|name| self.push(name));
        } else if text.starts_with('<') {
            self.0.pop();
        } else if let Some(names) = text.strip_prefix('?') {
            let one = |name: &str| match name {
                "__current__" => self.current().unwrap_or("0"),
                "__default__" => "text",
                "__grabbed__" => "default",
                name if known(name).is_some() => "1",
                _ => "0",
            };
            return Some(names.split(',').take(64).map(one).collect::<Vec<_>>().join(","));
        } else {
            // It takes the place of the last. Nothing, or a name nobody knows, is ours again.
            self.0.pop();
            self.push(text.strip_prefix('=').unwrap_or(text));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes_are_set_stacked_and_told() {
        let mut s = Shapes::default();
        assert_eq!(s.command("?__current__,__default__,__grabbed__").unwrap(), "0,text,default");
        assert_eq!(s.command("?pointer,crosshair,no-such-name,wait").unwrap(), "1,1,0,1");
        s.command("pointer");
        s.command(">wait,copy");
        assert_eq!(s.current(), Some("copy"));
        s.command("=grab");
        s.command("<");
        assert_eq!(s.current(), Some("wait"));
        s.command("<ignored");
        assert_eq!(s.current(), Some("pointer"));
        s.command("hand2");
        assert_eq!(s.command("?__current__").unwrap(), "pointer");
        s.command("");
        assert_eq!(s.current(), None);
        s.command("<");
        (0..1000).for_each(|_| drop(s.command(">help,wait,$(id)")));
        assert_eq!(s.0.len(), MOST);
    }
}
