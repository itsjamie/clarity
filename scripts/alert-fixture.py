"""Loopback-only metrics and notification receiver for test-alerting.sh."""

from http.server import BaseHTTPRequestHandler, HTTPServer
import json
from pathlib import Path
import time


started = time.monotonic()
expected = ["firing", "firing", "resolved"]


class Fixture(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        if self.path != "/metrics":
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Type", "text/plain; version=0.0.4")
        self.end_headers()
        self.wfile.write(f"clarity_voice_control_up {int(len(expected) <= 1)}\n".encode())

    def do_POST(self):
        if self.path != "/alerts" or not expected:
            return self.send_error(404)
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        [alert] = data["alerts"]
        assert data["receiver"] == "operator"
        assert alert["labels"]["alertname"] == "ClarityVoiceControlUnavailable"
        assert alert["status"] == data["status"] == expected[0]
        # Fail once to exercise retry before restoring the voice gauge.
        code = 503 if len(expected) == 3 else 200
        print(round(time.monotonic() - started), expected.pop(0), code)
        self.send_response(code)
        self.end_headers()
        if not expected:
            Path("/tmp/delivered").touch()


HTTPServer(("127.0.0.1", 9091), Fixture).serve_forever()
