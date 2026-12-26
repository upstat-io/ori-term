//! The clipboard of macOS, which has names of its own for what is common and takes any other.

use crate::clipboard::MOST;
use objc2_app_kit::NSPasteboard;
use objc2_foundation::{NSData, NSString};
use ori_vt::terminal::clip::{Part, Trouble};

const NAMED: [(&str, &str); 7] = [
    ("text/plain", "public.utf8-plain-text"),
    ("text/html", "public.html"),
    ("text/rtf", "public.rtf"),
    ("image/png", "public.png"),
    ("image/tiff", "public.tiff"),
    ("image/jpeg", "public.jpeg"),
    ("application/pdf", "com.adobe.pdf"),
];

fn name(kind: &str) -> &str {
    NAMED.iter().find(|n| n.0 == kind).map_or(kind, |n| n.1)
}

fn kind(name: String) -> Option<String> {
    let known = NAMED.iter().find(|n| n.1 == name).map(|n| n.0.to_string());
    known.or_else(|| (name.contains('/') && !name.contains(|c: char| c.is_whitespace() || c.is_control())).then_some(name))
}

pub struct Board;

impl Board {
    pub fn new() -> Option<Self> {
        Some(Self)
    }

    pub fn kinds(&self, primary: bool) -> Result<Vec<String>, Trouble> {
        if primary {
            return Err(Trouble::Missing);
        }
        // The system may change its own list, which ends the app if that is being walked through.
        let types = NSPasteboard::generalPasteboard().types().map(|t| t.to_vec()).unwrap_or_default();
        let mut kinds: Vec<String> = Vec::new();
        for kind in types.iter().filter_map(|t| kind(t.to_string())) {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        // Text first, as everywhere.
        kinds.sort_by_key(|k| k != "text/plain");
        Ok(kinds)
    }

    pub fn get(&self, primary: bool, wanted: &[String]) -> Result<Vec<(String, Vec<u8>)>, Trouble> {
        if primary {
            return Err(Trouble::Missing);
        }
        let board = NSPasteboard::generalPasteboard();
        let (mut room, mut found) = (MOST, Vec::new());
        for kind in wanted {
            let Some(data) = board.dataForType(&NSString::from_str(name(kind))) else { continue };
            room = room.checked_sub(data.length()).ok_or(Trouble::TooLarge)?;
            found.push((kind.clone(), data.to_vec()));
        }
        Ok(found)
    }

    pub fn put(&mut self, primary: bool, parts: Vec<Part>) -> Result<(), Trouble> {
        if primary {
            return Err(Trouble::Missing);
        }
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        for part in parts {
            // It is held once, however many names it has.
            let data = NSData::with_bytes(&part.data);
            for kind in &part.kinds {
                if !board.setData_forType(Some(&data), &NSString::from_str(name(kind))) {
                    return Err(Trouble::Failed);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_put_is_found() {
        let part = |kinds: &[&str], data: &[u8]| Part { kinds: kinds.iter().map(|k| k.to_string()).collect(), data: data.into() };
        let mut board = Board::new().unwrap();
        board.put(false, vec![part(&["text/plain"], "aä".as_bytes()), part(&["image/png", "a/b"], &[1, 2, 3])]).unwrap();
        assert_eq!(board.kinds(false).unwrap()[0], "text/plain");
        let found = board.get(false, &["text/plain", "a/b", "none/such"].map(String::from)).unwrap();
        assert_eq!(found, [("text/plain".to_string(), "aä".as_bytes().to_vec()), ("a/b".to_string(), vec![1, 2, 3])]);
        assert_eq!(board.kinds(true), Err(Trouble::Missing));
    }
}
