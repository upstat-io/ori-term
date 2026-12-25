//! Keeps other programs from reading what is typed, which the system does for whoever asks.
//! It is one state for the whole desktop: tools for shortcuts and for text stand still
//! meanwhile, whichever program has the keyboard.

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn EnableSecureEventInput() -> i32;
    fn DisableSecureEventInput() -> i32;
    #[cfg(test)]
    fn IsSecureEventInputEnabled() -> u8;
}

/// Nobody else reads the keyboard while this is there. The system counts how often it was
/// asked, so each is given back once, and it takes back what a program held that died.
pub struct Secret(());

impl Secret {
    pub fn keep() -> Option<Self> {
        // SAFETY: it takes nothing, and is called on the main thread.
        (unsafe { EnableSecureEventInput() } == 0).then_some(Self(()))
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        // SAFETY: as above, once for each time that it was asked for.
        unsafe { DisableSecureEventInput() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_given_back_when_it_goes() {
        // SAFETY: it only asks.
        let on = || unsafe { IsSecureEventInputEnabled() } != 0;
        assert!(!on(), "something else holds it");
        let secret = Secret::keep();
        assert!(secret.is_some() && on());
        drop(secret);
        assert!(!on());
    }
}
