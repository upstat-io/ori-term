//! Features of ours that are written in Lua, as plugins are. They use what every plugin
//! can and nothing else. Their manifests promise what they add, so that none of their
//! code is loaded before it is used.

use crate::manifest::{self, Manifest};

type File = (&'static str, &'static str);

/// By name, with their files.
const ALL: [(&str, [File; 2]); 3] = [
    ("hints", [(manifest::FILE, include_str!("../../../assets/plugins/hints/plugin.toml")), ("init", include_str!("../../../assets/plugins/hints/init.lua"))]),
    ("projects", [(manifest::FILE, include_str!("../../../assets/plugins/projects/plugin.toml")), ("init", include_str!("../../../assets/plugins/projects/init.lua"))]),
    ("segments", [(manifest::FILE, include_str!("../../../assets/plugins/segments/plugin.toml")), ("init", include_str!("../../../assets/plugins/segments/init.lua"))]),
];

pub const NAMES: [&str; 3] = [ALL[0].0, ALL[1].0, ALL[2].0];
/// Those that show nothing until they are asked for something.
pub const USUAL: [&str; 2] = ["hints", "projects"];

/// A file of one by its name, or a module by the name it is asked for.
pub fn file(name: &str, file: &str) -> Option<&'static str> {
    let (_, files) = ALL.iter().find(|a| a.0 == name)?;
    files.iter().find(|f| f.0 == file).map(|f| f.1)
}

pub fn manifest(name: &str) -> Option<Manifest> {
    file(name, manifest::FILE).map(|text| Manifest::parse(text).expect("those of our features are checked by a test"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_usual_ones_cost_nothing_until_they_are_used() {
        for name in NAMES {
            let manifest = manifest(name).unwrap();
            assert!(manifest::is_name(name) && !manifest.title.is_empty() && !manifest.description.is_empty());
            assert!(manifest.waits() || !USUAL.contains(&name), "{name} would run from the start");
            let own = |id: &str| id.split_once('.').is_some_and(|(owner, _)| owner == name);
            assert!(manifest.commands.iter().all(|c| own(&c.id)) && manifest.settings.iter().all(|s| own(&s.id)));
        }
    }
}
