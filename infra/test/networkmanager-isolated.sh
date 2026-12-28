#!/bin/bash
# Run ONLY in a throwaway container with --network none. All keys are generated
# inside the container and destroyed when it exits. No provider credentials.
set -euo pipefail
umask 077
trap 'echo "Fixture failed at line $LINENO" >&2' ERR
mkdir -p /etc/wireguard
: "${ROUTERUNE_ISOLATED_TEST:?explicit isolated-test marker required}"
[ "$ROUTERUNE_ISOLATED_TEST" = 1 ]
[ -f /.dockerenv ]
[ "$(ip -o link show | wc -l)" = 1 ]
mkdir -p /run/dbus /etc/NetworkManager/conf.d
cat > /etc/NetworkManager/conf.d/99-routerune-test.conf <<'CFG'
[keyfile]
unmanaged-devices=*,except:interface-name:rrtest0
CFG
dbus-daemon --system --fork --nopidfile
/usr/sbin/NetworkManager --no-daemon >/tmp/nm.log 2>&1 &
for _ in $(seq 1 20); do nmcli general status >/dev/null 2>&1 && break; sleep 1; done
nmcli general status
echo "Creating isolated peer network"
ip netns add rr-ci-peer
ip link add rr-ci-a type veth peer name rr-ci-b
ip link set rr-ci-b netns rr-ci-peer
ip addr add 192.0.2.1/30 dev rr-ci-a
ip link set rr-ci-a up
ip -n rr-ci-peer link set lo up
ip -n rr-ci-peer addr add 192.0.2.2/30 dev rr-ci-b
ip -n rr-ci-peer link set rr-ci-b up
echo "Generating ephemeral fixture keys"
wg genkey > /etc/wireguard/rr-client.key
wg pubkey < /etc/wireguard/rr-client.key > /etc/wireguard/rr-client.pub
wg genkey > /etc/wireguard/rr-peer.key
wg pubkey < /etc/wireguard/rr-peer.key > /etc/wireguard/rr-peer.pub
echo "Setting up private WireGuard peer"
ip -n rr-ci-peer link add rrpeer0 type wireguard
ip netns exec rr-ci-peer wg set rrpeer0 private-key /etc/wireguard/rr-peer.key listen-port 51820 peer "$(cat /etc/wireguard/rr-client.pub)" allowed-ips 10.251.254.1/32
ip -n rr-ci-peer addr add 10.251.254.2/32 dev rrpeer0
ip -n rr-ci-peer route add 10.251.254.1/32 dev rrpeer0
ip -n rr-ci-peer link set rrpeer0 up
cat > /etc/wireguard/rrtest0.conf <<CFG
[Interface]
PrivateKey = $(cat /etc/wireguard/rr-client.key)
Address = 10.251.254.1/32
[Peer]
PublicKey = $(cat /etc/wireguard/rr-peer.pub)
AllowedIPs = 10.251.254.2/32
Endpoint = 192.0.2.2:51820
CFG
echo "Importing test profile into NetworkManager"
nmcli connection import type wireguard file /etc/wireguard/rrtest0.conf
export ROUTERUNE_TEST_UUID="$(nmcli -g connection.uuid connection show id rrtest0)"
nmcli connection modify uuid "$ROUTERUNE_TEST_UUID" connection.autoconnect no
# Import can autoconnect; the actual entry point requires an inactive profile.
nmcli connection down uuid "$ROUTERUNE_TEST_UUID" >/dev/null 2>&1 || true
echo "Running real connection acceptance"
/acceptance/runner --ignored --nocapture
