//! Local UI choices. Sharing switches are keyed only by the core’s opaque local account slot.
use std::{fs, io::Write, path::Path};

use anyhow::Result;
use serde::{Deserialize, Serialize};

const FILE: &str = "native-window.json";

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sharing {
    pub typing: bool,
    pub public_receipts: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub show_mxid: bool,
    pub show_room_events: bool,
    pub panel_share: f32,
    pub window_hotkey: bool,
    pub sharing: std::collections::BTreeMap<String, Sharing>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            show_mxid: true,
            show_room_events: false,
            panel_share: 0.46,
            // An existing Electron installation can own the same accelerator.
            window_hotkey: false,
            sharing: Default::default(),
        }
    }
}

impl Preferences {
    pub fn load(dir: &Path) -> Self {
        let mut value: Self = fs::read(dir.join(FILE))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        if !(0.0..=1.0).contains(&value.panel_share) {
            value.panel_share = Self::default().panel_share;
        }
        value
    }

    pub fn save(&self) -> Result<()> {
        self.write(&crate::bridge::profile()?)
    }

    pub fn write(&self, dir: &Path) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        file.persist(dir.join(FILE))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_choices_survive_restart_and_never_cross_profiles() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let prefs = Preferences {
            show_mxid: false,
            panel_share: 0.57,
            window_hotkey: true,
            ..Default::default()
        };
        prefs.write(a.path()).unwrap();
        assert_eq!(Preferences::load(a.path()), prefs);
        assert_eq!(Preferences::load(b.path()), Preferences::default());
        Preferences::default().write(a.path()).unwrap();
        assert_eq!(Preferences::load(a.path()), Preferences::default());
        fs::write(
            a.path().join(FILE),
            br#"{"panel_share":3.0,"show_mxid":false}"#,
        )
        .unwrap();
        let restored = Preferences::load(a.path());
        assert!(!restored.show_mxid && !restored.window_hotkey);
        assert_eq!(restored.panel_share, 0.46);
        fs::write(a.path().join(FILE), b"broken").unwrap();
        assert_eq!(Preferences::load(a.path()), Preferences::default());
    }
}
