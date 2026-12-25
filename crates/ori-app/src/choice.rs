//! Settings that are one of a few words.

/// Declares a type whose values are words in the settings file, each written once: what the
/// settings offer comes from `WORDS`, and what is read is one of them.
macro_rules! words {
    ($(#[$about:meta])* $visible:vis enum $name:ident { $($(#[$each:meta])* $value:ident = $word:literal),+ $(,)? }) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
        $visible enum $name {
            $($(#[$each])* #[serde(rename = $word)] $value),+
        }

        impl $name {
            pub const WORDS: &[&str] = &[$($word),+];
        }
    };
}

pub(crate) use words;
