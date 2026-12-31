# Roadmap (development preview; no delivery dates)

- [x] Original Rust project, bounded local and user-owned WireGuard route probes, heuristic and tests.
- [x] Authorized local route directory and operator-only matched TCP benchmark against a separately owned test target.
- [x] Private self-hosted relay kit and documented operator trust model (not a hosted service).
- [x] Linux game-route dry-run planner and experimental explicitly feature-gated isolated helper; real WireGuard and egress verification still pending.
- [x] Lightweight native egui/eframe desktop prototype for Linux and Windows, with explicit personal full-device VPN controls on an existing authorized profile/service. This is not verified game routing.
- [x] Optional Go release-email service implementation, consent/unsubscribe and no mandatory account. Live deployment and delivery verification pending.
- [ ] Owner-operated remote test relays and repeat matched real-destination measurements. Evaluate path binding, route-change detection, UDP fixture, jitter/loss and confidence before making gameplay latency claims.
- [ ] Safe supported game-specific routing and physical Linux/Windows tests; do not bypass game or OS security controls.
- [ ] Accessibility, packaging, signing, checksum artifacts and clean-install acceptance.
- [ ] Stable-egress multipath research, deduplication and packet-loss experiments; evaluate feasibility.
- [ ] macOS only after safe platform-specific design and validation.

The project remains in development. Community membership does not grant access to a hosted relay, and there is no release schedule or claim of ping improvement.
