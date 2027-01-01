# Release process
No binary release exists yet. Keep development snapshots distinct from tested releases.

1. Review open security/functional regressions and approve scope against roadmap.
2. Build a clean checkout of the exact tag with the pinned Rust toolchain and committed Cargo.lock; run formatting, lint, unit/integration tests, locked release build. Record toolchain, OS, architecture and commit; don't claim cross-platform or bit-for-bit reproducibility without evidence.
3. Follow the [owner native preview acceptance checklist](owner-preview-acceptance.md). Verify installation and CLI behavior on supported Linux systems and native desktop behavior on Linux/Windows. Real WireGuard fixtures must be operator-authorized and isolated. Disposable controller tests exist, but physical game tests, actual game-traffic redirection and repeat gameplay RTT evidence remain pending.
4. Generate release notes, artifact SHA-256 checksums, third-party license inventory and SBOM if dependencies are introduced. Prefer provenance/signature verification and clear signing policy before distributing binaries.
   Native desktop CI attaches a separate target-specific Cargo dependency/license
   declaration inventory for Linux and Windows (exact checkout revision, Cargo.lock
   SHA-256, reachable default-feature resolution graph, package/version and registry
   lock checksums, declared license metadata or unavailable indicator). It does not
   include raw Cargo metadata, local paths, license text, binary-linkage analysis,
   signatures or an SBOM. Use it as a review input, not as proof of licensing
   compliance. Complete license notices and release-specific SBOM/provenance work
   remain separate release gates; the preview bundle inventory is unchanged.

5. Publish a marked pre-release only after maintainers review artifacts and security findings. Document limitations and rollback. Never ship secrets, private configs, game content or unsanctioned relay infrastructure.
6. Stable release requires supported functionality, safety and reproducibility criteria. No paid subscriptions or login required.
