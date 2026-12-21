pub mod plugin_bridge;

use std::path::PathBuf;

pub struct PluginManager;

impl PluginManager {
    /// Returns all Freedesktop `.desktop` application directories in precedence order.
    pub fn desktop_application_dirs() -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut push_unique = |p: PathBuf| {
            if !dirs.contains(&p) {
                dirs.push(p);
            }
        };

        let home = std::env::var("HOME").ok().map(PathBuf::from);
        push_unique(glib::user_data_dir().join("applications"));
        if let Some(ref h) = home {
            push_unique(h.join(".local/share/applications"));
            push_unique(h.join(".local/share/flatpak/exports/share/applications"));
        }
        push_unique(PathBuf::from("/var/lib/flatpak/exports/share/applications"));
        push_unique(PathBuf::from("/var/lib/snapd/desktop/applications"));
        if let Ok(xdg_dirs) = std::env::var("XDG_DATA_DIRS") {
            for entry in xdg_dirs.split(':').filter(|s| !s.trim().is_empty()) {
                push_unique(PathBuf::from(entry).join("applications"));
            }
        }
        push_unique(PathBuf::from("/usr/local/share/applications"));
        push_unique(PathBuf::from("/usr/share/applications"));
        dirs
    }
}
