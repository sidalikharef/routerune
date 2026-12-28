# Security policy
RouteRune is an experimental route measurement tool, not a production VPN or security boundary. No supported stable releases yet.

Report suspected vulnerabilities using the repository's GitHub private vulnerability reporting if enabled. If unavailable, open a minimal public issue requesting a private contact channel without disclosing the vulnerability or credentials. Never disclose tunnel private keys, personal data or exploit details in public issues. Include the affected commit, minimal safe reproduction, threat model and mitigation ideas; avoid testing other people's systems. Maintainers will triage when available; no SLA is promised.

Use only local listeners or operator-authorized WireGuard peers. Current route verification is observational and is not atomic to the TCP connect; it cannot guarantee egress if an administrator concurrently changes routes. No relay discovery, public endpoint probes or privileged changes. Do not grant root to the CLI. Never put keys in command arguments, issues, logs or commits.
