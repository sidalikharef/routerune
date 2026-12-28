# Roadmap (proposed; no delivery dates)
- [x] Original Rust project, bounded local and user-owned WireGuard route probes, heuristic and tests.
- [ ] Authenticated direct/relay measurement against the same destination, UDP fixture and confidence intervals; path binding, route-change detection, controlled latency/loss test.
- [ ] Self-hosted relay provisioning design and documented operator trust model.
- [ ] Linux per-app network namespace/cgroup route plans, narrow privileged helper, fail-safe cleanup and egress verification with disposable integration tests.
- [ ] Tauri desktop prototype; accessibility, game profiles, connect/disconnect with explicit user consent.
- [ ] Linux package/release signing and checksum artifacts; clean-install testing.
- [ ] Optional Go release-email service, consent/unsubscribe, no account.
- [ ] Stable-egress multipath research, deduplication and packet loss experiments; evaluate feasibility.
- [ ] Windows/macOS only after safe platform-specific design and validation.
