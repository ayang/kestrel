#!/usr/bin/env python3
"""A minimal org.freedesktop.portal.GlobalShortcuts mock for testing Kestrel.

It implements the host Registry gate, CreateSession and BindShortcuts, replies
to every BindShortcuts, and emits an Activated signal with a test activation
token after each successful bind. Registration requires an installed
`<app-id>.desktop` entry, mirroring xdg-desktop-portal's GDesktopAppInfo check.
"""
import os
import time

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

PORTAL_PATH = "/org/freedesktop/portal/desktop"
REQ_PREFIX = "/org/freedesktop/portal/desktop/request"
SESSION_PREFIX = "/org/freedesktop/portal/desktop/session"
SHORTCUT_ID = "kestrel-show"  # fallback when no shortcut was bound yet

dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
name = dbus.service.BusName("org.freedesktop.portal.Desktop", bus)

def unique_id(sender):
    return str(sender).lstrip(":").replace(".", "_")

def reply_response(request_path, results):
    msg = dbus.lowlevel.SignalMessage(
        request_path, "org.freedesktop.portal.Request", "Response"
    )
    msg.append(dbus.UInt32(0), signature="u")
    msg.append(results, signature="a{sv}")
    bus.send_message(msg)
    print("mock: Response ->", request_path, flush=True)

class Portal(dbus.service.Object):
    def __init__(self):
        super().__init__(bus, PORTAL_PATH)
        self.sessions = {}
        self.registered_senders = {}
        self.last_shortcut_ids = {}

    @dbus.service.method(
        "org.freedesktop.host.portal.Registry",
        in_signature="sa{sv}",
        out_signature="",
        sender_keyword="sender",
    )
    def Register(self, app_id, options, sender=None):
        app_id = str(app_id)
        directories = []
        data_home = os.environ.get("XDG_DATA_HOME") or os.path.expanduser(
            "~/.local/share"
        )
        directories.append(os.path.join(data_home, "applications"))
        for directory in os.environ.get(
            "XDG_DATA_DIRS", "/usr/local/share:/usr/share"
        ).split(":"):
            if directory:
                directories.append(os.path.join(directory, "applications"))
        if not any(
            os.path.isfile(os.path.join(directory, f"{app_id}.desktop"))
            for directory in directories
        ):
            raise dbus.exceptions.DBusException(
                f"Could not register app ID: App info not found for '{app_id}'",
                name="org.freedesktop.portal.Error.Failed",
            )
        self.registered_senders[str(sender)] = app_id
        print("mock: Register", sender, app_id, flush=True)

    @dbus.service.method(
        "org.freedesktop.portal.GlobalShortcuts",
        in_signature="a{sv}",
        out_signature="o",
        sender_keyword="sender",
    )
    def CreateSession(self, options, sender=None):
        if str(sender) not in self.registered_senders:
            raise dbus.exceptions.DBusException(
                "An app id is required",
                name="org.freedesktop.portal.Error.NotAllowed",
            )
        token = str(options.get("handle_token", "req"))
        session_token = str(options.get("session_handle_token", "session"))
        uid = unique_id(sender)
        request_path = f"{REQ_PREFIX}/{uid}/{token}"
        session_path = f"{SESSION_PREFIX}/{uid}/{session_token}"
        self.sessions[session_path] = True
        print("mock: CreateSession", sender, options, "->", session_path, flush=True)
        results = dbus.Dictionary(
            {"session_handle": dbus.String(session_path, variant_level=1)},
            signature="sv",
        )
        GLib.timeout_add(80, lambda: reply_response(request_path, results) and False)
        return dbus.ObjectPath(request_path)

    @dbus.service.method(
        "org.freedesktop.portal.GlobalShortcuts",
        in_signature="oa(sa{sv})sa{sv}",
        out_signature="o",
        sender_keyword="sender",
    )
    def BindShortcuts(self, session_handle, shortcuts, parent_window, options, sender=None):
        token = str(options.get("handle_token", "req"))
        uid = unique_id(sender)
        request_path = f"{REQ_PREFIX}/{uid}/{token}"
        out = []
        self.last_shortcut_ids[str(session_handle)] = SHORTCUT_ID
        for shortcut in shortcuts:
            sid = str(shortcut[0])
            self.last_shortcut_ids[str(session_handle)] = sid
            config = shortcut[1]
            description = str(config.get("description", "Shortcut"))
            trigger = str(config.get("preferred_trigger", "ALT+space"))
            out.append(
                (
                    dbus.String(sid),
                    dbus.Dictionary(
                        {
                            "description": dbus.String(description, variant_level=1),
                            "trigger_description": dbus.String(trigger, variant_level=1),
                        },
                        signature="sv",
                    ),
                )
            )
        print("mock: BindShortcuts", session_handle, shortcuts, "->", out, flush=True)
        results = dbus.Dictionary(
            {
                "shortcuts": dbus.Array(out, signature="(sa{sv})", variant_level=1),
            },
            signature="sv",
        )
        GLib.timeout_add(80, lambda: reply_response(request_path, results) and False)
        GLib.timeout_add(300, lambda: self.emit_activated(session_handle) and False)
        return dbus.ObjectPath(request_path)

    @dbus.service.method(
        "org.freedesktop.portal.GlobalShortcuts",
        in_signature="o",
        out_signature="a(sa{sv})",
        sender_keyword="sender",
    )
    def ListShortcuts(self, session_handle, sender=None):
        raise dbus.exceptions.DBusException("not implemented", name="org.freedesktop.DBus.Error.NotSupported")

    def emit_activated(self, session_handle):
        msg = dbus.lowlevel.SignalMessage(
            PORTAL_PATH, "org.freedesktop.portal.GlobalShortcuts", "Activated"
        )
        msg.append(dbus.ObjectPath(str(session_handle)), signature="o")
        shortcut_id = self.last_shortcut_ids.get(str(session_handle), SHORTCUT_ID)
        msg.append(dbus.String(shortcut_id), signature="s")
        msg.append(dbus.UInt64(int(time.time() * 1000)), signature="t")
        msg.append(
            dbus.Dictionary(
                {"activation_token": dbus.String("mock-activation-token", variant_level=1)},
                signature="sv",
            ),
            signature="a{sv}",
        )
        bus.send_message(msg)
        print("mock: Activated", session_handle, shortcut_id, flush=True)

    @dbus.service.method(
        "org.freedesktop.portal.GlobalShortcuts",
        in_signature="",
        out_signature="",
    )
    def Close(self):
        pass

    @dbus.service.method(
        "org.freedesktop.DBus.Properties",
        in_signature="ss",
        out_signature="v",
    )
    def Get(self, interface, prop):
        if str(interface) == "org.freedesktop.portal.GlobalShortcuts" and str(prop) == "version":
            return dbus.UInt32(2, variant_level=1)
        raise dbus.exceptions.DBusException(
            "no such property", name="org.freedesktop.DBus.Error.UnknownProperty"
        )

    @dbus.service.method(
        "org.freedesktop.DBus.Properties",
        in_signature="s",
        out_signature="a{sv}",
    )
    def GetAll(self, interface):
        if str(interface) != "org.freedesktop.portal.GlobalShortcuts":
            return dbus.Dictionary({}, signature="sv")
        return dbus.Dictionary({"version": dbus.UInt32(1, variant_level=1)}, signature="sv")

    @dbus.service.method(
        "org.freedesktop.DBus.Introspectable",
        in_signature="",
        out_signature="s",
    )
    def Introspect(self):
        return """<node>
  <interface name="org.freedesktop.portal.GlobalShortcuts">
    <method name="CreateSession">
      <arg type="a{sv}" direction="in"/>
      <arg type="o" direction="out"/>
    </method>
    <method name="BindShortcuts">
      <arg type="o" direction="in"/>
      <arg type="a(sa{sv})" direction="in"/>
      <arg type="s" direction="in"/>
      <arg type="a{sv}" direction="in"/>
      <arg type="o" direction="out"/>
    </method>
    <property name="version" type="u" access="read"/>
    <signal name="Activated">
      <arg type="o"/><arg type="s"/><arg type="t"/><arg type="a{sv}"/>
    </signal>
  </interface>
</node>"""

portal = Portal()
print("mock: ready", flush=True)
GLib.MainLoop().run()
