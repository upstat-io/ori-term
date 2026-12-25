//! Data that programs send as text.

use crate::graphics::Fault;
use crate::parser::make_room;
use base64::Engine;
use base64::engine::DecodePaddingMode;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};

/// Programs differ on whether they pad.
pub(super) const BASE64: GeneralPurpose =
    GeneralPurpose::new(&base64::alphabet::STANDARD, GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent));

/// More text than this is decoded while others can look at the terminal.
pub(super) const LONG: usize = 256 << 10;

/// Text that is cut anywhere, given on in whole fours, as four letters make three bytes.
#[derive(Debug, Default)]
pub(super) struct Fours {
    /// Up to three letters that wait for the next piece.
    rest: Vec<u8>,
}

impl Fours {
    pub fn take(&mut self, mut text: &[u8], mut give: impl FnMut(&[u8])) {
        if !self.rest.is_empty() {
            let (more, after) = text.split_at(text.len().min(4 - self.rest.len()));
            self.rest.extend_from_slice(more);
            text = after;
            if self.rest.len() < 4 {
                return;
            }
            give(&std::mem::take(&mut self.rest));
        }
        let (whole, rest) = text.split_at(text.len() / 4 * 4);
        if !whole.is_empty() {
            give(whole);
        }
        self.rest.extend_from_slice(rest);
    }

    pub fn is_whole(&self) -> bool {
        self.rest.is_empty()
    }

    /// What is left when no more comes, which is whole too if it has no padding.
    pub fn end(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.rest)
    }
}

/// Data that may come in parts, of which no more is kept than there may be.
pub(super) struct Gathered {
    data: Vec<u8>,
    most: usize,
    fault: Option<Fault>,
}

impl Gathered {
    /// Into `data`, which is empty and may have room already.
    pub fn new(data: Vec<u8>, most: Result<usize, Fault>) -> Self {
        Self { data, most: most.unwrap_or(0), fault: most.err() }
    }

    /// Takes the next part, unless something was wrong before.
    pub fn take(&mut self, text: &[u8]) {
        if self.fault.is_some() {
            return;
        }
        let (more, room) = (text.len() / 4 * 3, self.most - self.data.len());
        make_room(&mut self.data, more + 3, self.most);
        self.fault = if more > room + 3 {
            Some(Fault::TooLarge)
        } else if BASE64.decode_vec(text, &mut self.data).is_err() {
            Some(Fault::Invalid)
        } else {
            (self.data.len() > self.most).then_some(Fault::TooLarge)
        };
        if self.fault.is_some() {
            self.data = Vec::new();
        }
    }

    pub fn fault(&self) -> Option<Fault> {
        self.fault
    }

    pub fn finish(self) -> Result<Vec<u8>, Fault> {
        self.fault.map_or(Ok(self.data), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cut_anywhere_is_given_on_in_fours() {
        let text = b"abcdefghijklm";
        for first in 0..=text.len() {
            for second in first..=text.len() {
                let (mut fours, mut given) = (Fours::default(), Vec::new());
                for piece in [&text[..first], &text[first..second], &text[second..]] {
                    fours.take(piece, |four| {
                        assert!(!four.is_empty() && four.len() % 4 == 0);
                        given.extend_from_slice(four);
                    });
                }
                assert_eq!((&given[..], &fours.end()[..], fours.end().len()), (&text[..12], &text[12..], 0));
            }
        }
    }

    #[test]
    fn what_is_too_large_or_wrong_is_let_go_of_and_stays_so() {
        let most = 9 << 20;
        let mut data = Gathered::new(Vec::new(), Ok(most));
        let part = vec![b'A'; 4 << 20];
        (0..3).for_each(|_| data.take(&part));
        assert_eq!((data.fault(), data.data.len()), (None, most));
        data.take(b"AAAA");
        assert_eq!((data.fault(), data.data.capacity()), (Some(Fault::TooLarge), 0));
        data.take(b"AAAA");
        assert_eq!(data.finish(), Err(Fault::TooLarge));
        let mut data = Gathered::new(Vec::new(), Ok(9));
        data.take(b"A*AA");
        assert_eq!(data.finish(), Err(Fault::Invalid));
    }
}
