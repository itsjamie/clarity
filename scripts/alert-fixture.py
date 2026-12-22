"""Loopback-only metrics and notification receiver for test-alerting.sh."""

from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import time


started = time.monotonic()
eviction = "ClarityVoiceEvictionUnconfirmed"
control = "ClarityVoiceControlUnavailable"
expected = {name: ["firing", "firing", "resolved"] for name in (eviction, control)}
scrapes = 0


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        global scrapes
        if self.path != "/metrics":
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Type", "text/plain; version=0.0.4")
        self.end_headers()
        # Establish a baseline before incrementing the counter. Only break
        # the control probe once the separate eviction alert was delivered.
        healthy = len(expected[eviction]) > 1 or len(expected[control]) <= 1
        self.wfile.write((
            f"clarity_voice_control_up {int(healthy)}\n"
            "# TYPE clarity_group_voice_unconfirmed_evictions_total counter\n"
            f"clarity_group_voice_unconfirmed_evictions_total {int(scrapes >= 2)}\n"
        ).encode())
        scrapes += 1

    def do_POST(self):
        if self.path != "/alerts":
            return self.send_error(404)
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        [alert] = data["alerts"]
        assert data["receiver"] == "operator"
        name = alert["labels"]["alertname"]
        assert data["groupLabels"] == {"alertname": name}
        pending = expected[name]
        assert pending and alert["status"] == data["status"] == pending[0]
        # Reject the first notification for each alert independently.
        code = 503 if len(pending) == 3 else 200
        print(round(time.monotonic() - started), name, pending.pop(0), code)
        self.send_response(code)
        self.end_headers()
        if not any(expected.values()):
            Path("/tmp/delivered").touch()


HTTPServer(("127.0.0.1", 9091), Fixture).serve_forever()
