# Release process
No binary release exists yet. Keep development snapshots distinct from tested releases.

1. Review open security/functional regressions and approve scope against roadmap.
2. Build a clean checkout of the exact tag with the pinned Rust toolchain and committed Cargo.lock; run formatting, lint, unit/integration tests, locked release build. Record toolchain, OS, architecture and commit; don't claim cross-platform or bit-for-bit reproducibility without evidence.
3. Verify installation and CLI behavior on supported Linux systems and native desktop behavior on Linux/Windows. Real WireGuard fixtures must be operator-authorized and isolated. Disposable controller tests exist, but physical game tests, actual game-traffic redirection and repeat gameplay RTT evidence remain pending.
4. Generate release notes, artifact SHA-256 checksums, third-party license inventory and SBOM if dependencies are introduced. Prefer provenance/signature verification and clear signing policy before distributing binaries.
5. Publish a marked pre-release only after maintainers review artifacts and security findings. Document limitations and rollback. Never ship secrets, private configs, game content or unsanctioned relay infrastructure.
6. Stable release requires supported functionality, safety and reproducibility criteria. No paid subscriptions or login required.
