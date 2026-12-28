#!/usr/bin/env python3
"""Single-threaded, zero-payload private TCP handshake probe for RouteRune."""
import argparse
import socket
import time

def serve(address, count=0):
    if address not in ("127.0.0.1", "10.77.77.1"):
        raise ValueError("Only the configured private relay or loopback may listen")
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind((address, 19090))
        sock.listen(16)
        completed = 0
        while count == 0 or completed < count:
            connection, _ = sock.accept()
            # Never read or reflect traffic; authentication is WireGuard peer ACL.
            connection.close()
            completed += 1
            time.sleep(0.025)

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bind", choices=("127.0.0.1", "10.77.77.1"), default="127.0.0.1")
    args = parser.parse_args()
    serve(args.bind)
