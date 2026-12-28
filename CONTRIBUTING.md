# Contributing
Open a focused issue describing the problem, acceptance criteria, and intended platform. Discuss changes that affect packet transport, privileged operations, privacy or deployment before building them. Do not include customer data, game captures, real credentials, relay keys or unconsented public probe targets.

## Development
Rust 1.85.1 is pinned; install iproute2 on Linux. Build from a clean checkout:
```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --locked --release
```
Use loopback listeners or disposable, explicitly authorized WireGuard fixtures. CI intentionally does not provision network devices or probe external systems. Describe actual test evidence and what remains unverified.

## Pull requests
Fork, create a feature branch, write focused changes and regression tests, and use descriptive commits. Include affected scope, risk, migration/rollback (if relevant), observed test outputs and documentation. No unrelated reformatting, copied proprietary code, secrets, artificial benchmark results or claims of untested support.

By contributing, you agree to license your original contributions under Apache-2.0 unless otherwise agreed in writing. Preserve required upstream notices. Report vulnerabilities privately using SECURITY.md.
