//! Windows, tabs and panes as pure data.
//!
//! A [`Session`] is a value. Every rearrangement is one operation,
//! [`Session::rearrange`], which takes a [`Part`] out and puts it at a [`Place`].
//! It either succeeds and says what changed, or leaves the session as it was.
//! While something is dragged, the same operation runs on a copy.
//!
//! No I/O, threads, clock or GPU, and no knowledge of what a pane shows.

#![forbid(unsafe_code)]

mod arrange;
mod choice;
mod drop;
mod exact;
mod floating;
mod groups;
mod layout;
mod saved;
mod session;
pub mod title;
mod tree;

pub use arrange::{Arrangement, Large};
pub use choice::Whole;
pub use drop::{Target, View};
pub use exact::{Cells, Given};
pub use floating::{Float, FloatId, Floating, Room};
pub use groups::{Bar, Carried, Group, GroupId, Row};
pub use layout::{Divider, DividerId, Frame, Layout, Rect, Size};
pub use saved::{Invalid, SavedChild, SavedFloat, SavedGroup, SavedNode, SavedSession, SavedTab, SavedWindow};
pub use session::{Change, Closed, Delta, Name, Part, Place, Refusal, Session, Spot, Tab, TabColors, TabId, Window, WindowId};
pub use tree::{Axis, ContentId, MAX_DEPTH, MAX_PANES, Node, Pane, PaneId, Side, Split, SplitId};
