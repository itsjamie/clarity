"""Exercise the Linux shortcut driver on a throwaway bus without keyboard input."""

import os
import subprocess
import sys

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib


PATH = "/org/freedesktop/portal/desktop"
NAME = "org.freedesktop.portal.Desktop"
SHORTCUTS = "org.freedesktop.portal.GlobalShortcuts"
CONTROL = "org.clarity.TestShortcuts"


class Portal(dbus.service.Object):
    def __init__(self, bus):
        self.bus = bus
        self.deny = True
        self.denials = 0
        self.session = None
        super().__init__(bus, PATH)

    def emit(self, path, interface, name, signature, *args):
        signal = dbus.lowlevel.SignalMessage(path, interface, name)
        signal.append(*args, signature=signature)
        self.bus.send_message(signal)

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="ss", out_signature="v")
    def Get(self, interface, key):
        assert interface == SHORTCUTS and key == "version"
        return dbus.UInt32(1)

    def respond(self, sender, options, result, status=0):
        path = f"{PATH}/request/{sender[1:].replace('.', '_')}/{options['handle_token']}"
        GLib.idle_add(self.emit, path, "org.freedesktop.portal.Request",
                      "Response", "ua{sv}", status, result)
        return dbus.ObjectPath(path)

    @dbus.service.method(SHORTCUTS, in_signature="a{sv}", out_signature="o", sender_keyword="sender")
    def CreateSession(self, options, sender):
        owner = sender[1:].replace(".", "_")
        self.session = f"{PATH}/session/{owner}/{options['session_handle_token']}"
        return self.respond(sender, options, {"session_handle": self.session})

    @dbus.service.method(SHORTCUTS, in_signature="oa{sv}", out_signature="o", sender_keyword="sender")
    def ListShortcuts(self, session, options, sender):
        assert session == self.session
        return self.respond(sender, options, {"shortcuts": dbus.Array([], signature="(sa{sv})")})

    @dbus.service.method(SHORTCUTS, in_signature="oa(sa{sv})sa{sv}", out_signature="o", sender_keyword="sender")
    def BindShortcuts(self, session, requested, parent, options, sender):
        assert session == self.session and len(requested) == 1
        key, details = requested[0]
        assert key == "push-to-talk" and details["preferred_trigger"] == "F8"
        if self.deny:
            self.denials += 1
            return self.respond(sender, options, {}, 1)
        granted = [(key, {"description": "Talk", "trigger_description": "F9"})]
        return self.respond(sender, options, {"shortcuts": dbus.Array(granted, signature="(sa{sv})")})

    @dbus.service.method(CONTROL, in_signature="s", out_signature="")
    def Step(self, action):
        if action in ("deny", "grant"):
            self.deny = action == "deny"
        elif action in ("press", "release"):
            event = "Activated" if action == "press" else "Deactivated"
            self.emit(PATH, SHORTCUTS, event, "osta{sv}", self.session, "push-to-talk", 1, {})
        elif action == "changed":
            self.emit(PATH, SHORTCUTS, "ShortcutsChanged", "oa(sa{sv})", self.session, [])
        elif action == "closed":
            self.emit(self.session, "org.freedesktop.portal.Session", "Closed", "a{sv}", {})
        elif action == "owner":
            self.bus.release_name(NAME)
        else:
            raise ValueError(action)


def run(binary, address):
    bus = dbus.bus.BusConnection(address)
    portal = Portal(bus)
    bus.request_name(NAME)
    bus.request_name(CONTROL)
    env = dict(os.environ, DBUS_SESSION_BUS_ADDRESS=address)
    loop = GLib.MainLoop()
    command = [binary, "--ignored", "private_portal_releases_held_presses", "--nocapture"]
    with subprocess.Popen(command, env=env, stdout=subprocess.PIPE, text=True) as test:
        def poll():
            if test.poll() is None:
                return True
            loop.quit()
            return False

        def timeout():
            if test.poll() is None:
                test.kill()
            return False

        GLib.timeout_add(25, poll)
        GLib.timeout_add_seconds(30, timeout)
        loop.run()
        output, _ = test.communicate()
        print(output)
        if (test.returncode or "test result: ok. 1 passed;" not in output
                or portal.denials != 1 or bus.name_has_owner(NAME)):
            raise SystemExit("Shortcut lifecycle check failed")
    portal.remove_from_connection()


if __name__ == "__main__":
    DBusGMainLoop(set_as_default=True)
    with subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address=1"],
                          stdout=subprocess.PIPE, text=True) as daemon:
        try:
            address = daemon.stdout.readline().strip()
            if not address.startswith("unix:"):
                raise SystemExit("Missing private session bus")
            run(sys.argv[1], address)
        finally:
            daemon.terminate()
