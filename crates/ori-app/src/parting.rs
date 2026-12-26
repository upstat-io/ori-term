//! Letting closed windows go, and what has to wait meanwhile.

use crate::app::Signal;
use crate::window::Window;
use winit::event::WindowEvent;
use winit::window::WindowId;

/// Something that came from outside the main thread or from the system.
pub enum Happened {
    Signal(Signal),
    Window(WindowId, WindowEvent),
}

/// The window library forgets closed windows only at the end of the next turn of its loop,
/// and ends the app if it hears of one after that: making a window takes in news of all
/// others, such as that one is on a screen of another scale. So none may be made until then,
/// and events wait.
#[derive(Default)]
pub struct Parting {
    /// Closed, and to be let go at the end of this turn.
    leaving: Vec<Window>,
    /// The system is letting windows go, which takes it until the end of this turn.
    on: bool,
    held: Vec<Happened>,
}

/// Takes a window from the screen while its picture is still there. Windows fades it out, and
/// a window whose picture went first is black until then. The last ones would even stay until
/// the app is gone, as nobody hears any more that they are to be destroyed.
pub fn fade(window: &Window) {
    if cfg!(windows) {
        window.handle.set_visible(false);
    }
}

impl Parting {
    pub fn close(&mut self, windows: impl Iterator<Item = Window>) {
        self.leaving.extend(windows.inspect(fade));
    }

    /// What can be seen to now, or nothing if it has to wait.
    pub fn now(&mut self, what: Happened) -> Option<Happened> {
        // Drawing opens no window, and must not wait.
        if self.on && !matches!(what, Happened::Window(_, WindowEvent::RedrawRequested)) {
            self.held.push(what);
            return None;
        }
        Some(what)
    }

    /// What had to wait.
    pub fn waited(&mut self) -> Vec<Happened> {
        self.on = false;
        std::mem::take(&mut self.held)
    }

    /// The windows to let go of now.
    pub fn part(&mut self) -> Vec<Window> {
        self.on = !self.leaving.is_empty();
        std::mem::take(&mut self.leaving)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_drawing_goes_on_while_windows_part() {
        let mut parting = Parting { on: true, ..Parting::default() };
        let of = |event: WindowEvent| Happened::Window(WindowId::dummy(), event);
        assert!(parting.now(Happened::Signal(Signal::Settings)).is_none() && parting.now(of(WindowEvent::Focused(true))).is_none());
        assert!(parting.now(of(WindowEvent::RedrawRequested)).is_some());
        assert_eq!(parting.waited().len(), 2);
        assert!(parting.now(Happened::Signal(Signal::Settings)).is_some() && parting.waited().is_empty());
    }
}
