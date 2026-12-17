#!/usr/bin/env python3
"""Minimal org.kde.StatusNotifierWatcher for exercising the tray service.

It accepts every StatusNotifierItem, reports that a host is registered, and
prints every registration. It is only a D-Bus protocol fixture; it does not
display a tray icon.
"""

import os
import sys

import dbus
import dbus.mainloop.glib
import dbus.service
from gi.repository import GLib

WATCHER_NAME = "org.kde.StatusNotifierWatcher"
WATCHER_PATH = "/StatusNotifierWatcher"


class Watcher(dbus.service.Object):
    def __init__(self, bus):
        name = dbus.service.BusName(WATCHER_NAME, bus)
        super().__init__(name, WATCHER_PATH)
        self.registered_items = []

    def _value(self, name):
        if name == "RegisteredStatusNotifierItems":
            return dbus.Array(self.registered_items, signature="s")
        if name == "IsStatusNotifierHostRegistered":
            return dbus.Boolean(True)
        if name == "ProtocolVersion":
            return dbus.Int32(0)
        raise dbus.exceptions.DBusException(
            f"Unknown property {name}",
            name="org.freedesktop.DBus.Error.UnknownProperty",
        )

    @dbus.service.method(
        WATCHER_NAME, in_signature="s", out_signature="", sender_keyword="sender"
    )
    def RegisterStatusNotifierItem(self, service, sender=None):
        self.registered_items.append(str(service))
        print("watcher: RegisterStatusNotifierItem", sender, service, flush=True)
        if os.environ.get("MOCK_WATCHER_LOG"):
            with open(os.environ["MOCK_WATCHER_LOG"], "a", encoding="utf-8") as log:
                log.write(f"{sender} {service}\n")

    @dbus.service.method(WATCHER_NAME, in_signature="s", out_signature="")
    def RegisterStatusNotifierHost(self, service):
        print("watcher: RegisterStatusNotifierHost", service, flush=True)

    @dbus.service.method(
        "org.freedesktop.DBus.Properties",
        in_signature="ss",
        out_signature="v",
    )
    def Get(self, interface, name):
        print("watcher: Get", interface, name, flush=True)
        return self._value(str(name))

    @dbus.service.method(
        "org.freedesktop.DBus.Properties",
        in_signature="s",
        out_signature="a{sv}",
    )
    def GetAll(self, interface):
        print("watcher: GetAll", interface, flush=True)
        return dbus.Dictionary(
            {
                "RegisteredStatusNotifierItems": dbus.Array(
                    self.registered_items, signature="s"
                ),
                "IsStatusNotifierHostRegistered": dbus.Boolean(True),
                "ProtocolVersion": dbus.Int32(0),
            },
            signature="sv",
        )


def main():
    dbus.mainloop.glib.DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus()
    Watcher(bus)
    print("watcher: ready", flush=True)
    loop = GLib.MainLoop()
    try:
        loop.run()
    except KeyboardInterrupt:
        sys.exit(0)


if __name__ == "__main__":
    main()
