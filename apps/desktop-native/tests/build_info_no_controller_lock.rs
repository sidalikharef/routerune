#![cfg(feature = "gui")]

use std::{
    fs,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn actual_build_info_cli_does_not_create_controller_or_user_data() {
    let root = std::env::temp_dir().join(format!(
        "routerune-build-info-lock-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let output = Command::new(env!("CARGO_BIN_EXE_routerune-desktop"))
        .arg("--build-info")
        .env("HOME", &root)
        .env("LOCALAPPDATA", &root)
        .env("XDG_DATA_HOME", &root)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let info: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(info["app_id"], "cc.sidalikharef.RouteRune");
    assert_eq!(info.as_object().unwrap().len(), 6);
    assert_eq!(
        fs::read_dir(&root).unwrap().count(),
        0,
        "--build-info must exit before any controller marker or preferences are created"
    );
}
