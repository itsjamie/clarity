#!/usr/bin/env python3
"""Probe one authenticated UDP allocation on the local coturn listener.

Read the app container's environment JSON on stdin. Never log the input,
credentials, addresses or server-supplied text. No media or permissions.
"""

import base64
from contextlib import contextmanager
import hashlib
import hmac
import json
import os
import socket
import struct
import sys
import time


def attr(kind, value):
    return struct.pack("!HH", kind, len(value)) + value + bytes(-len(value) % 4)


def exchange(sock, method, attrs, key=None):
    # RFC 8489 MESSAGE-INTEGRITY includes its TLV in the header length.
    tx = os.urandom(12)
    size = len(attrs) + (24 if key else 0)
    packet = struct.pack("!HHI", method, size, 0x2112A442) + tx + attrs
    if key:
        packet += attr(8, hmac.digest(key, packet, "sha1"))
    sock.send(packet)
    data = sock.recv(4096)
    kind, size, cookie = struct.unpack_from("!HHI", data)
    if cookie != 0x2112A442 or data[8:20] != tx or len(data) != size + 20:
        raise ValueError()
    fields = {}
    offset = 20
    while offset < len(data):
        tag, length = struct.unpack_from("!HH", data, offset)
        end = offset + 4 + length
        if end > len(data):
            raise ValueError()
        value = data[offset + 4:end]
        if tag == 8 and key:
            signed = data[:2] + struct.pack("!H", end - 20) + data[4:offset]
            if not hmac.compare_digest(value, hmac.digest(key, signed, "sha1")):
                raise ValueError()
            fields[tag] = value
            break
        fields[tag] = value
        offset = end + (-length % 4)
    if kind == method | 0x110:
        error = fields[9]
        return (error[2] & 7) * 100 + error[3], fields
    if kind != method | 0x100 or not key or 8 not in fields:
        raise ValueError()
    return 0, fields


class ReleaseFailed(Exception):
    pass


@contextmanager
def allocation(env):
    secret = env["TURN_SHARED_SECRET"].encode()
    if not secret:
        raise ValueError()
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.settimeout(2)
        sock.connect(("127.0.0.1", int(env.get("TURN_PORT", "3478"))))
        # RFC 8656 Allocate, followed by Refresh with zero lifetime to release.
        udp = attr(0x19, bytes([17, 0, 0, 0]))
        code, challenge = exchange(sock, 3, udp)
        if code != 401:
            yield "challenge_failed"
            return
        realm = challenge[0x14]
        user = f"{int(time.time()) + 60}:monitor".encode()
        password = base64.b64encode(hmac.digest(secret, user, "sha1"))
        key = hashlib.md5(b":".join([user, realm, password])).digest()
        auth = attr(6, user) + attr(0x14, realm) + attr(0x15, challenge[0x15])
        code, reply = exchange(sock, 3, udp + attr(0x0D, struct.pack("!I", 60)) + auth, key)
        if code:
            yield {401: "auth_failed", 486: "quota_reached", 508: "capacity_exhausted"}.get(
                code, "allocation_failed"
            )
            return
        try:
            yield "ok" if 0x16 in reply else "invalid_response"
        finally:
            try:
                code, released = exchange(sock, 4, attr(0x0D, bytes(4)) + auth, key)
            except OSError as error:
                raise ReleaseFailed() from error
            if code or released.get(0x0D) != bytes(4):
                raise ReleaseFailed()


def check(env):
    try:
        with allocation(env) as result:
            return result
    except ReleaseFailed:
        return "release_failed"


if __name__ == "__main__":
    try:
        settings = dict(item.split("=", 1) for item in json.load(sys.stdin)
                        if item.startswith(("TURN_SHARED_SECRET=", "TURN_PORT=")))
        result = check(settings)
    except OSError:
        result = "unreachable"
    except (ValueError, KeyError, IndexError, TypeError, AttributeError, OverflowError, struct.error):
        result = "invalid_input_or_response"
    print("clarity_turn_allocation=" + result)
    sys.exit(0 if result == "ok" else 1)
