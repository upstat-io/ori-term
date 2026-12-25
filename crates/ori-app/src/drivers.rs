//! Which graphics driver to start on Linux, so that launching is quick and a
//! laptop's second GPU sleeps on.
//!
//! The Vulkan loader opens every driver that is installed, often a dozen, which
//! takes longer than all else at launch. And Mesa's Vulkan drivers open every GPU
//! to see whether it is theirs, which takes seconds if one has to wake. Mesa's
//! OpenGL opens only the one the desktop is drawn with.

/// The loader's own variable: which driver files to read, by name.
pub const SELECT: &str = "VK_LOADER_DRIVERS_SELECT";

/// Set by people who choose the driver themselves.
const CHOSEN: [&str; 4] = [SELECT, "VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES"];

/// The kernel drivers whose Vulkan and OpenGL come from Mesa.
const MESA: [&str; 5] = ["nouveau", "amdgpu", "radeon", "i915", "xe"];

/// The files for a kernel driver. Any other has them all read, as usual.
fn files(kernel: &str) -> Option<&'static str> {
    Some(match kernel {
        "nvidia" => "*nvidia*",
        "nouveau" => "*nouveau*",
        "amdgpu" | "radeon" => "*radeon*,*amd*",
        "i915" | "xe" => "*intel*",
        _ => return None,
    })
}

/// The kernel driver of each GPU. First comes the one the firmware showed its
/// first picture on: that in the processor, on a laptop with two.
fn gpus() -> Vec<String> {
    let mut found = Vec::new();
    for device in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().map(|c| c.path().join("device")) {
        // Render nodes and connectors lead to the same devices; cards alone count.
        let is_card = device.parent().and_then(|p| p.file_name()?.to_str()?.strip_prefix("card")).is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()));
        let driver = std::fs::read_link(device.join("driver")).ok().and_then(|d| Some(d.file_name()?.to_str()?.to_string()));
        if let Some(driver) = driver.filter(|_| is_card) {
            let boot = std::fs::read(device.join("boot_vga")).is_ok_and(|v| v.starts_with(b"1"));
            found.insert(if boot { 0 } else { found.len() }, driver);
        }
    }
    found
}

/// Names the interface to try first, `vulkan` or `opengl`, for drivers that get
/// one of them wrong.
const GRAPHICS: &str = "ORI_TERM_GRAPHICS";

pub fn opengl_first() -> bool {
    match std::env::var(GRAPHICS) {
        Ok(name) => name == "opengl",
        Err(_) => wakes_another(&gpus()),
    }
}

fn wakes_another(gpus: &[String]) -> bool {
    gpus.len() > 1 && MESA.contains(&gpus[0].as_str())
}

/// What to set [`SELECT`] to, if anything.
pub fn choice() -> Option<&'static str> {
    if !cfg!(target_os = "linux") || CHOSEN.iter().any(|name| std::env::var_os(name).is_some()) {
        return None;
    }
    files(gpus().first()?)
}

/// The variable, if it says what [`choice`] says and not what a person wants.
pub fn chosen() -> Option<&'static str> {
    let said = std::env::var(SELECT).ok()?;
    (Some(said.as_str()) == files(gpus().first()?)).then_some(SELECT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_hardware_keeps_every_driver() {
        assert_eq!(files("virtio-pci"), None);
        assert_eq!(files("i915"), files("xe"));
    }

    #[test]
    fn opengl_goes_first_only_where_vulkan_would_open_another_gpu() {
        let first = |names: &[&str]| wakes_another(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert!(first(&["i915", "nouveau"]) && first(&["amdgpu", "nvidia"]));
        assert!(!first(&["i915"]) && !first(&["nvidia", "amdgpu"]) && !first(&[]));
    }
}
