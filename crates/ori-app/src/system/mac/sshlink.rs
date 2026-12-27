//! Links that begin with `ssh:`. Any page and any message can have one, and terminals have run
//! what such a link had in it. So only what can be nothing but a name, a host and a port is let
//! through, in letters that mean nothing to a shell or to ssh.

use std::net::Ipv6Addr;

/// More than any name on a network has.
const LONGEST: usize = 255;

/// What follows the name of the program, or nothing if there is anything else in the link.
pub fn read(link: &str) -> Option<Vec<String>> {
    const BEGINS: &str = "ssh://";
    let rest = link.get(..BEGINS.len()).filter(|b| b.eq_ignore_ascii_case(BEGINS)).map(|_| &link[BEGINS.len()..])?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let (user, place) = rest.split_once('@').map_or((None, rest), |(user, place)| (Some(user), place));
    let (host, port) = match place.strip_prefix('[') {
        Some(inner) => {
            let (host, port) = inner.split_once(']')?;
            host.parse::<Ipv6Addr>().ok()?;
            (host, if port.is_empty() { None } else { Some(port.strip_prefix(':')?) })
        }
        None => {
            let (host, port) = place.split_once(':').map_or((place, None), |(host, port)| (host, Some(port)));
            (Some(host).filter(|h| is_plain(h))?, port)
        }
    };
    if user.is_some_and(|user| !is_plain(user)) {
        return None;
    }
    let mut words = Vec::new();
    if let Some(port) = port {
        // Reading a number would let a plus sign through.
        let number = Some(port).filter(|p| p.chars().all(|c| c.is_ascii_digit()))?.parse::<u16>().ok().filter(|p| *p > 0)?;
        words.extend(["-p".to_string(), number.to_string()]);
    }
    words.push(user.map_or(host.to_string(), |user| format!("{user}@{host}")));
    Some(words)
}

/// With a dash in front it would be an option.
fn is_plain(name: &str) -> bool {
    (1..=LONGEST).contains(&name.len()) && !name.starts_with('-') && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_a_host_and_a_port_get_through() {
        for (link, words) in [
            ("ssh://example.org", "example.org"),
            ("SSH://example.org/", "example.org"),
            ("ssh://me@example.org", "me@example.org"),
            ("ssh://my.name_1-x@host-2:2222/", "-p 2222 my.name_1-x@host-2"),
            ("ssh://192.0.2.7:22", "-p 22 192.0.2.7"),
            ("ssh://me@[fe80::1]:65535", "-p 65535 me@fe80::1"),
            ("ssh://[::1]", "::1"),
        ] {
            assert_eq!(read(link).map(|w| w.join(" ")).as_deref(), Some(words), "{link}");
        }
    }

    fn refused(links: &[&str]) {
        for link in links {
            assert_eq!(read(link), None, "{link:?}");
        }
    }

    /// `-oProxyCommand=` has ssh run a program, and stood in the place of the host and of the name.
    #[test]
    fn nothing_becomes_an_option() {
        refused(&["ssh://-oProxyCommand=id", "ssh://-oProxyCommand=id/", "ssh://-F.@host", "ssh://-l@host", "ssh://me@-V", "ssh://-V", "ssh://host:-1", "ssh://[-V]"]);
    }

    #[test]
    fn nothing_means_something_to_a_shell() {
        for sign in " \t;&|<>()$`\\\"'*?~#=!{}^,".chars() {
            refused(&[&format!("ssh://ho{sign}st"), &format!("ssh://m{sign}e@host"), &format!("ssh://host:2{sign}2"), &format!("ssh://host{sign}")]);
        }
    }

    #[test]
    fn nothing_ends_the_line_or_steers_the_terminal() {
        for sign in ['\n', '\r', '\0', '\x1b', '\x03', '\x7f', '\u{85}', '\u{9b}', '\u{2028}', '\u{202e}'] {
            refused(&[&format!("ssh://ho{sign}st"), &format!("ssh://host{sign}"), &format!("ssh://m{sign}e@host"), &format!("ssh://host:22{sign}")]);
        }
    }

    /// Ssh puts something of its own in place of a percent sign, and a page can hide any sign so.
    #[test]
    fn nothing_is_written_in_another_way() {
        refused(&["ssh://ho%0ast", "ssh://%2doProxyCommand=id", "ssh://%h", "ssh://m%20e@host", "ssh://hóst", "ssh://hоst"]);
    }

    #[test]
    fn nothing_else_may_be_in_it() {
        refused(&["ssh://me:secret@host", "ssh://a@b@host", "ssh://host/path", "ssh://host//", "ssh://host?x", "ssh://me;fingerprint=x@host", "ssh://", "ssh://@host", "ssh://me@", "ssh:///", "ssh:host", "sftp://host", "", "ssh", "é://host"]);
        refused(&[&format!("ssh://{}", "a".repeat(LONGEST + 1))]);
    }

    #[test]
    fn a_port_is_a_number_that_there_is() {
        refused(&["ssh://host:", "ssh://host:0", "ssh://host:65536", "ssh://host:+22", "ssh://host:2x", "ssh://host:22:22", "ssh://[::1]22", "ssh://[::1", "ssh://::1", "ssh://[host]", "ssh://[fe80::1%25en0]"]);
    }
}
