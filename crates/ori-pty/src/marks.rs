//! What tells programs which terminal they are in.

use ori_vt::terminal::FEATURES;

/// What other terminals and multiplexers set in what they start. Ours may have been started
/// from there, and programs would take it for one of them: send what only that one
/// understands, talk to its socket, or refuse to run within themselves. The last two are what the
/// desktop gave our own start for coming forward: used up, they keep later windows behind.
const OF_OTHERS: [&str; 38] = [
    "ALACRITTY_LOG", "ALACRITTY_SOCKET", "ALACRITTY_WINDOW_ID", "COLORFGBG", "ConEmuANSI", "ConEmuPID", "GHOSTTY_BIN_DIR", "GHOSTTY_RESOURCES_DIR",
    "GHOSTTY_SURFACE_ID", "ITERM_PROFILE", "ITERM_SESSION_ID", "KITTY_LISTEN_ON", "KITTY_PID", "KITTY_PUBLIC_KEY", "KITTY_WINDOW_ID", "KONSOLE_VERSION",
    "LC_TERMINAL", "LC_TERMINAL_VERSION", "STY", "TERM_SESSION_ID", "TMUX", "TMUX_PANE", "VTE_VERSION", "WEZTERM_PANE", "WEZTERM_UNIX_SOCKET", "WINDOWID",
    "WT_PROFILE_ID", "WT_SESSION", "XTERM_LOCALE", "XTERM_SHELL", "XTERM_VERSION", "ZELLIJ", "ZELLIJ_PANE_ID", "ZELLIJ_SESSION_NAME", "WARP_IS_LOCAL_SHELL_SESSION", "TERMINATOR_UUID",
    "DESKTOP_STARTUP_ID", "XDG_ACTIVATION_TOKEN",
];

const OWN: [(&str, &str); 5] = [
    ("TERM", "xterm-256color"),
    ("COLORTERM", "truecolor"),
    ("TERM_PROGRAM", "ori-term"),
    ("TERM_PROGRAM_VERSION", env!("CARGO_PKG_VERSION")),
    ("TERM_FEATURES", FEATURES),
];

/// Before anything that the person wants in it, which counts.
pub fn put(builder: &mut crate::system::Command) {
    OF_OTHERS.iter().for_each(|name| builder.env_remove(name));
    OWN.iter().for_each(|(name, value)| builder.env(name, value));
}

#[cfg(test)]
mod tests {
    use crate::{Spec, command};

    #[test]
    fn programs_are_told_of_this_terminal_and_of_no_other() {
        let inherited = [("KITTY_WINDOW_ID", "1"), ("VTE_VERSION", "7600"), ("TMUX", "/x,1,0"), ("TERM", "dumb"), ("TERM_PROGRAM", "WezTerm"), ("DESKTOP_STARTUP_ID", "menu_TIME5"), ("XDG_ACTIVATION_TOKEN", "5"), ("EDITOR", "vi")];
        let inherited = inherited.map(|(name, value)| (name.into(), value.into())).into();
        let spec = Spec { environment: [("COLORTERM".into(), Some("24bit".into())), ("WINDOWID".into(), Some("7".into()))].into(), ..Spec::default() };
        let made = command(&spec, Some(&inherited));
        let told = |name: &str| made.get_env(name).map(|v| v.to_string_lossy().into_owned());
        assert_eq!(["KITTY_WINDOW_ID", "VTE_VERSION", "TMUX", "DESKTOP_STARTUP_ID", "XDG_ACTIVATION_TOKEN"].map(told), [const { None }; 5]);
        assert_eq!(["TERM", "TERM_PROGRAM", "TERM_PROGRAM_VERSION", "EDITOR"].map(told), ["xterm-256color", "ori-term", env!("CARGO_PKG_VERSION"), "vi"].map(|v| Some(v.into())));
        assert_eq!(told("TERM_FEATURES").as_deref(), Some(ori_vt::terminal::FEATURES));
        assert_eq!(["COLORTERM", "WINDOWID"].map(told), ["24bit", "7"].map(|v| Some(v.into())), "the person's own count");
    }
}
