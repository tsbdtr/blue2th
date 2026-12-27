# SPDX-License-Identifier: MIT OR Apache-2.0
"""A BlueZ whose speakers can be switched off.

python-dbusmock's own bluez5 template, with two changes:

- its `Connect` and `Disconnect` announce the new state without storing it, so a
  later read of `Connected` still answers the old one (seen with 0.39.0);
- `SetPower` takes a speaker out of reach: it drops, and refuses to connect until
  it is switched on again. Without it, the backend's own reconnection would bring
  a lost speaker back at once.
"""

import dbus
from dbusmock import mockobject
from dbusmock.templates import bluez5
from dbusmock.templates.bluez5 import *  # noqa: F403  the template dbusmock loads
from dbusmock.templates.bluez5 import BLUEZ_MOCK_IFACE, DEVICE_IFACE

_out_of_reach = set()


def _set_connected(device, connected):
    device.connected = connected
    device.UpdateProperties(DEVICE_IFACE, {"Connected": dbus.Boolean(connected)})


def _connect(device):
    if str(device.props[DEVICE_IFACE]["Address"]) in _out_of_reach:
        raise dbus.exceptions.DBusException("Page Timeout", name="org.bluez.Error.Failed")
    _set_connected(device, True)


def _disconnect(device):
    _set_connected(device, False)


# `AddDevice` looks both up in its own module when it creates a device.
bluez5.Connect = _connect
bluez5.Disconnect = _disconnect


@dbus.service.method(BLUEZ_MOCK_IFACE, in_signature="ssb", out_signature="")
def SetPower(_self, adapter, address, on):
    address = str(address)
    path = f"/org/bluez/{adapter}/dev_{address.replace(':', '_')}"
    device = mockobject.objects[path]
    if on:
        _out_of_reach.discard(address)
    else:
        _out_of_reach.add(address)
        _set_connected(device, False)
