use std::process::Command;
fn run(args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_routerune-windows-adapter"))
        .args(args)
        .output()
        .unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8(out.stdout).unwrap(),
    )
}
#[test]
fn machine_readable_status_and_blocked_mutations() {
    let (code, json) = run(&["status"]);
    assert_eq!(code, 0);
    assert!(json.contains("\"status\":\"preview_only\""));
    assert!(json.contains("\"live_apply_enabled\":false"));
    for command in ["apply", "disconnect"] {
        for args in [vec![command], vec![command, "--consent"]] {
            let (code, json) = run(&args);
            assert_eq!(code, 2);
            assert!(json.contains("\"status\":\"blocked\""));
            assert!(json.contains("\"changed\":false"));
        }
    }
    let (code, json) = run(&["plan"]);
    assert_eq!(code, 1);
    assert!(json.contains("\"status\":\"invalid_input\""));
}
