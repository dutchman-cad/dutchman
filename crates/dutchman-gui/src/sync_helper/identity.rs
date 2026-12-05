//! Dutchman Sync's Windows identity: its AppUserModelID.
//!
//! Windows groups a program's taskbar button and notifications under an AppUserModelID.
//! Without one of its own, toasts are sent under PowerShell's id: the header reads "Windows
//! PowerShell" and Windows' per-app notification settings cannot be set for Dutchman Sync.
//! The installer (`assets/windows/dutchman.wxs`) puts the id on the Start menu shortcut and
//! registers it with its display name under `HKCU\Software\Classes\AppUserModelId`; a test
//! keeps the file and this constant in step. Toasts are sent with the id (`notify.rs`).

/// The AppUserModelID of Dutchman Sync.
pub const APP_USER_MODEL_ID: &str = "DutchmanCAD.DutchmanSync";

#[cfg(test)]
mod tests {
    #[test]
    fn installer_shortcut_carries_the_same_id() {
        let wxs = include_str!("../../../../assets/windows/dutchman.wxs");
        let sync_shortcut = wxs
            .split("<Shortcut ")
            .find(|part| part.starts_with("Id=\"DutchmanSyncShortcut\""))
            .unwrap_or_default();
        let property = format!(
            "<ShortcutProperty Key=\"System.AppUserModel.ID\" Value=\"{}\"",
            super::APP_USER_MODEL_ID
        );
        let shortcut_end = sync_shortcut.find("</Shortcut>").unwrap_or(0);
        assert!(
            sync_shortcut
                .get(..shortcut_end)
                .is_some_and(|body| body.contains(&property)),
            "the Dutchman Sync shortcut needs {property}"
        );
    }

    #[test]
    fn installer_registers_the_id_with_its_display_name() {
        let wxs = include_str!("../../../../assets/windows/dutchman.wxs");
        let key = format!(
            "Key=\"Software\\Classes\\AppUserModelId\\{}\" Name=\"DisplayName\"",
            super::APP_USER_MODEL_ID
        );
        assert!(
            wxs.contains(&key),
            "the installer needs a registry value {key}"
        );
    }

    #[test]
    fn id_is_a_valid_app_user_model_id() {
        // At most 128 characters, no spaces.
        assert!(super::APP_USER_MODEL_ID.len() <= 128);
        assert!(!super::APP_USER_MODEL_ID.contains(' '));
    }
}
