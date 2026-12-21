"""Read-only check of the provisioned Clarity Grafana and Prometheus stack."""

import argparse
import base64
import http.client
import json
import math
import os
from pathlib import Path
import re
import sys
from urllib.parse import urlencode


def verify_dashboard(expected, actual):
    # Grafana adds defaults to provisioned panels. Compare the fields
    # maintained here, including presentation changes that preserve PromQL.
    def panels(dashboard):
        return [(p["id"], p["type"], p["title"], p["gridPos"], p["datasource"]["uid"],
                 [(t["refId"], t["expr"], t.get("legendFormat")) for t in p["targets"]])
                for p in dashboard["panels"]]

    if not expected["panels"] or panels(actual) != panels(expected):
        sys.exit("Provisioned panels differ from this checkout")


def verify_backup(ages):
    if len(ages) != 1 or not -60 <= ages[0] <= 26 * 3600:
        sys.exit("Missing, failed or stale backup verification. Check the job, mount and clock")


def check(port, groups, voice, alerting):
    password = os.environ["GRAFANA_ADMIN_PASSWORD"]
    auth = base64.b64encode(("admin:" + password).encode()).decode()

    def get(path):
        # Never follow redirects or pass the local password through a proxy.
        conn = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
        try:
            conn.request("GET", "/api/" + path, headers={"Authorization": "Basic " + auth})
            response = conn.getresponse()
            if response.status != 200:
                sys.exit(f"Grafana request failed (HTTP {response.status})")
            return json.loads(response.read(2**20))
        finally:
            conn.close()

    def prometheus(path):
        return get("datasources/proxy/uid/clarity/api/v1/" + path)["data"]

    source = Path(__file__).resolve().parents[1] / "deploy/monitoring/dashboard.json"
    dashboard = json.loads(source.read_text(encoding="utf-8"))
    verify_dashboard(dashboard, get("dashboards/uid/clarity-share")["dashboard"])
    expected = [(panel["id"], panel["datasource"]["uid"], target["expr"])
                for panel in dashboard["panels"] for target in panel["targets"]]
    if not expected:
        sys.exit("No dashboard queries to verify")

    def values(expr):
        result = prometheus("query?" + urlencode({"query": expr}))["result"]
        return [float(series["value"][1]) for series in result]

    required = ['up{job="clarity"}']
    if groups or voice:
        required.append("clarity_group_worker_up")
    if voice:
        required.append("clarity_voice_control_up")
    if alerting:
        managers = prometheus("alertmanagers")["activeAlertmanagers"]
        if [item["url"] for item in managers] != ["http://127.0.0.1:9093/api/v2/alerts"]:
            sys.exit("Expected one local Alertmanager in Prometheus discovery")
        required.extend(['up{job="clarity-alertmanager"}',
                         'alertmanager_config_last_reload_successful{job="clarity-alertmanager"}'])
    for expr in required:
        if values(expr) != [1]:
            sys.exit(f"Missing or unhealthy: {expr}")
    if groups or voice:
        # Use the scrape server's clock. Do not wait for rule evaluation.
        verify_backup(values("time() - (clarity_group_backup_verified_timestamp_seconds > 0)"))
    checked = 0
    for panel, uid, expr in expected:
        if "clarity_group_" in expr and not (groups or voice):
            continue
        if expr == "clarity_voice_control_up" and not voice:
            continue
        if 'job="clarity-alertmanager"' in expr and not alerting:
            continue
        samples = values(expr)
        if uid != "clarity" or not samples or not all(map(math.isfinite, samples)):
            sys.exit(f"Missing or invalid samples in panel {panel}: {expr}")
        if "alertmanager_notifications_failed_total" in expr and samples != [0]:
            sys.exit("Check failed webhook notifications in the last 15 minutes")
        checked += 1
    rules = [rule for group in prometheus("rules")["groups"]
             if group["name"] == "clarity" for rule in group["rules"]]
    definitions = source.with_name("alerts.yml").read_text(encoding="utf-8")
    names = re.findall(r"^\s*- alert: (\w+)$", definitions, re.MULTILINE)
    if not names or sorted(names) != sorted(rule["name"] for rule in rules):
        sys.exit("Loaded Clarity alert names differ from this checkout")
    if any(r["health"] != "ok" or r["state"] != "inactive" for r in rules):
        sys.exit("Check Clarity rule evaluation and pending or firing alerts")
    print(f"Verified {checked} dashboard queries and {len(rules)} inactive rules")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", type=int, default=3030)
    parser.add_argument("--groups", action="store_true")
    parser.add_argument("--voice", action="store_true", help="also checks groups")
    parser.add_argument("--alerting", action="store_true", help="require local Alertmanager and webhook metrics")
    args = parser.parse_args()
    try:
        check(args.port, args.groups, args.voice, args.alerting)
    except (KeyError, TypeError, ValueError, OSError, http.client.HTTPException):
        sys.exit("Check Grafana credentials, port, provisioning and Prometheus responses")
