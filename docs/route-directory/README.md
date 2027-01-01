# Private route directory and pre-match selection

The standalone Rust library in crates/route-directory is a deliberately offline
building block. It has no dependency, filesystem, network, WireGuard or OS
route mutation. It is not yet wired into the game-launch UI or a live
measurement adapter. No public service, accounts, remote manifest downloads,
credentials or real hosted relay addresses are shipped.

## Local approval and directory import

The bundled examples/directory.documentation.tsv is a non-routable
documentation example, not a real relay list. Import rejects those addresses.
To use a private self-hosted relay, first configure its tunnel and private
probe using the separate operator deployment guide. Each row in an actual
local manifest has five tab-separated fields:

    id    provider-id    region    private-probe-socket    local-profile-id

Use literal tabs, exact identifiers (lowercase ASCII letters/digits, hyphen,
underscore), approved region tags (paris, marseille, amsterdam, frankfurt,
london, madrid, other) and numeric RFC1918 IPv4 or IPv6 ULA private probe
addresses with nonzero ports. Local profile IDs are opaque slugs, not paths,
commands, credentials or URLs. Public WireGuard endpoint and private keys stay
in the separately managed local WireGuard configuration. The manifest contains
no public endpoint.

The reusable `validate_manifest()` function checks metadata before authorization
and reports a fixed category and source line without echoing input. Both staging
and final import use it, including duplicate relay and profile identifiers.
Validation alone never approves relays. The native preview stages files separately
from existing authorizations: malformed files and failed imports leave prior
plans intact, and explicit revocation only removes local per-game planning state.

An application must **explicitly import and approve** each entry independently:
inspect the locally owned profile, verify that the operator has permission
to use the relay for that game, inspect private probe address and associated
interface, and construct Approval with exact matching Relay and approved game
IDs. An approval must not be automatically constructed from untrusted manifest
text. Never read private keys into this module. Persist approvals locally
with restricted permissions; if the provider, region, profile, or probe
changes, require a fresh decision. No signature verifier or remote trust chain
is implemented; only trusted local import is supported. If a future official
directory is distributed, add independently pinned signature verification,
expiry and revocation before trusting downloaded metadata.

## Region recommendations

Treat a geographic label as operator-provided metadata, not authenticated
geolocation or a network quality measurement. For CS2, the application can
pass Paris then Marseille as preferred regions, but use that order **only
to break equal measured relay scores**. An authorized relay in any other
region may win if its comparable evidence is better. Direct routing stays
the default when evidence is missing, incompatible or not meaningfully better.

Do not choose a city based on a game's title alone: the actual game/test
server's address, transport, ISP, congestion and relay egress matter.
No latency improvement is promised by this module.

## Measurement adapter contract

Target is the same game ID, exact authorized server socket, TCP/UDP transport
and benchmark-method identifier for direct and each relay. The adapter must
validate that it measured the actual authorized target through the intended
path and verified egress, with same request type, size and test methodology.
The input is not a measurement service; it cannot verify the truth of
caller-supplied metrics. A relay's private TCP handshake is explicitly
ineligible: select() rejects MeasurementKind::RelayTcpHandshake, not
mislabels it as UDP/game RTT.

Each comparable observation contains timestamp, total sent, received,
median target RTT and jitter in integer microseconds. Selection requires
5–128 attempts and at least three successes, age at most 300 seconds,
candidate/direct timestamp skew at most 60 seconds, and exactly one
sample record per candidate. A candidate with >25% failures is ineligible.
The score is:

    median RTT + 2 × jitter + 4 ms × failure-percent

A relay wins only if its score beats the direct baseline by at least 5 ms.
Equal or insufficient improvement stays direct. Equal relay scores prefer
the requested region order, then lexicographic ID. All limits are explicit
heuristics to tune from repeat experiments, not guaranteed game performance.
The shared offline `evaluate()` API returns a typed baseline result and an
eligibility result for every approved relay for the target game. It includes
the exact median, jitter penalty, integer loss basis points, loss penalty and
total score components, or an explicit rejection (e.g. expired, future,
different target/method, handshake-only, absent/duplicate measurement,
excessive loss or incompatible round age). `select()` uses that same
evaluation. Unknown or unapproved candidate IDs are not included in the
report. The native developer workspace refreshes the report on the local
clock and gives an explicit direct fallback; it never changes the existing
plan or pinned session automatically. Measurements and the report stay in memory unless the operator explicitly copies a redacted JSON projection. That projection carries only anonymous candidate slots, fixed eligibility categories, aggregate scores, policy units and relative freshness; it omits target and relay metadata or exact timestamps. No data is collected by this evaluation.

Do not use unauthorized endpoints or game-provider servers to collect test data.

## Preserve egress throughout the match

The first successful pre-match decision may be pinned by PinnedSession.connect.
Subsequent connect attempts return AlreadyConnected while any selection is
active, including direct. A newly observed faster relay is advisory only.
The only way to permit a new choice is explicit disconnect, after which
the next session may be selected before matchmaking.

This is a policy guard, not a network enforcement mechanism. The caller must
verify the existing route and egress before enabling a profile, avoid
mid-match teardown, avoid silent auto-switch after relay failure and show
a reconnect prompt after the match. If the game already has a live session,
do not change routing. A health warning does not authorize switching or
automatic fallback to a different egress. No keys or credentials are
managed by the selection crate.

## Verification

    cargo test --locked --offline --manifest-path crates/route-directory/Cargo.toml
    cargo build --release --locked --offline --manifest-path crates/route-directory/Cargo.toml

Unit fixtures cover rejection of documentation/public/unsafe probe addresses,
unapproved or modified provider/region/profile metadata, incompatible protocols,
relay handshake, stale rounds, duplicate observations, high loss, direct tie,
jitter/loss penalties, deterministic region tie and session pinning.
Fixtures make no network calls. The actual route measurement adapter,
WireGuard profile binding, OS egress validation, complete UI integration and
physical host acceptance remain separate tasks.
