"""Run a bounded, disposable SFU for the SSH benchmark. Receives JSON on stdin."""
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import select
import socket
import subprocess
import sys
import tarfile
import tempfile
import time

cfg = json.loads(sys.stdin.readline())
ip = str(ipaddress.IPv4Address(cfg["ip"]))
port = int(cfg["port"])
if not 1024 <= port <= 65535 or not ipaddress.ip_address(ip).is_global:
    raise ValueError("Expected a public IPv4 address and unprivileged UDP port")

def check_free(address, number, kind):
    with socket.socket(socket.AF_INET, kind) as sock:
        if kind == socket.SOCK_STREAM:
            # A completed SSH tunnel may leave TCP connections in TIME_WAIT.
            sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        sock.bind((address, number))
        if kind == socket.SOCK_STREAM:
            sock.listen(1)

check_free(ip, port, socket.SOCK_DGRAM)
check_free("127.0.0.1", 17880, socket.SOCK_STREAM)
config = {
    "port": 17880, "bind_addresses": ["127.0.0.1"],
    "keys": {"localtest": cfg["secret"]},
    "rtc": {"node_ip": ip, "use_external_ip": False,
            "ips": {"includes": [ip + "/32"]}, "tcp_port": 0, "udp_port": port},
}
url = "https://github.com/livekit/livekit/releases/download/v1.14.1/livekit_1.14.1_linux_amd64.tar.gz"
digest = "29343c0fec9fd0ef87e68fd339eb7aae4b8c9c22217db7b5695bb0290f91eb54"
with tempfile.TemporaryDirectory(prefix="clarity-voice-") as lab:
    archive = Path(lab, "lab.tar.gz")
    subprocess.run(["curl", "-fsSL", "--max-time", "40", "--max-filesize", "100000000",
                    "-o", str(archive), url], check=True)
    with archive.open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != digest:
            raise ValueError("Unexpected LiveKit archive checksum")
    binary = Path(lab, "livekit-server")
    with tarfile.open(archive) as bundle:
        member = bundle.getmember("livekit-server")
        if not member.isfile():
            raise ValueError("Expected regular file")
        binary.write_bytes(bundle.extractfile(member).read())
    binary.chmod(0o700)
    os.nice(10)
    env = {"LIVEKIT_CONFIG": json.dumps(config), "GOMEMLIMIT": "300MiB",
           "GOMAXPROCS": "1", "HOME": lab, "TMPDIR": lab}
    server = subprocess.Popen([str(binary), "--bind", "127.0.0.1"], env=env, cwd=lab,
                              stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        proc = Path("/proc", str(server.pid))
        deadline = time.monotonic() + 120
        for _ in range(100):
            if server.poll() is not None:
                raise RuntimeError("Private voice server failed to start")
            try:
                with socket.create_connection(("127.0.0.1", 17880), timeout=0.5):
                    print("ready", flush=True)
                    break
            except OSError:
                time.sleep(0.1)
        else:
            raise TimeoutError("Private voice server did not become ready")
        while server.poll() is None and time.monotonic() < deadline:
            if not select.select([sys.stdin], [], [], 1)[0]:
                continue
            if sys.stdin.readline().strip() != "sample":
                break
            fields = (proc / "stat").read_text().split()
            print(json.dumps({"at": time.monotonic(),
                              "cpu": (int(fields[13]) + int(fields[14])) / os.sysconf("SC_CLK_TCK"),
                              "peakKiB": int((proc / "status").read_text().split("VmHWM:")[1].split()[0]),
                              "hostTx": int(Path("/sys/class/net/eth0/statistics/tx_bytes").read_text())}),
                  flush=True)
        if server.poll() is not None:
            raise RuntimeError("Private voice server exited early")
    finally:
        if server.poll() is None:
            server.terminate()
            try:
                server.wait(4)
            except subprocess.TimeoutExpired:
                server.kill()
                server.wait()
print("clean", flush=True)
