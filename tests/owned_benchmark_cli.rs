// SPDX-License-Identifier: Apache-2.0
//! No actual benchmark or network operation: exercising only preflight rejection.
use std::process::{Command, Stdio};

#[test]
fn redacted_option_retains_authorization_and_interactive_preflight() {
    let base = [
        "benchmark-owned",
        "--owned-target",
        "93.184.216.34:19090",
        "--direct-interface",
        "direct-test",
        "--relay-interface",
        "relay-test",
        "--redacted-json",
    ];
    for (flags, expected) in [
        (vec![], "Explicit target permission"),
        (
            vec!["--i-own-or-am-authorized"],
            "interactive Linux terminal",
        ),
        (
            vec!["--redacted-json"],
            "Unknown or duplicate benchmark option",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_routerune"))
            .args(base)
            .args(flags)
            .stdin(Stdio::null())
            .output()
            .expect("launch preflight-only CLI");
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{stderr}");
        assert!(!stderr.contains("93.184.216.34"));
        assert!(!stderr.contains("direct-test"));
        assert!(!stderr.contains("relay-test"));
    }
}
