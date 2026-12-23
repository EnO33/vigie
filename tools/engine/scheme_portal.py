import gi, signal, sys
gi.require_version('Gio', '2.0')
from gi.repository import Gio, GLib
# Fake org.freedesktop.portal.Settings. argv[1]: file holding the color-scheme value (0, 1 or 2).
# SIGUSR1 emits SettingChanged with the current value.
VALUE = sys.argv[1]
XML = """<node><interface name="org.freedesktop.portal.Settings">
<method name="ReadOne"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
</interface></node>"""
PATH, IFACE = '/org/freedesktop/portal/desktop', 'org.freedesktop.portal.Settings'
bus = {}

def val():
    with open(VALUE) as f:
        return int(f.read().strip())

def call(conn, sender, path, iface, method, params, inv):
    inv.return_value(GLib.Variant('(v)', (GLib.Variant('u', val()),)))

def on_bus(conn, name):
    conn.register_object(PATH, Gio.DBusNodeInfo.new_for_xml(XML).interfaces[0], call, None, None)
    bus['c'] = conn

def emit():
    bus['c'].emit_signal(None, PATH, IFACE, 'SettingChanged',
                         GLib.Variant('(ssv)', ('org.freedesktop.appearance', 'color-scheme', GLib.Variant('u', val()))))
    return True

GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGUSR1, emit)
Gio.bus_own_name(Gio.BusType.SESSION, 'org.freedesktop.portal.Desktop', Gio.BusNameOwnerFlags.NONE,
                 on_bus, lambda c, n: print('READY', flush=True), None)
GLib.MainLoop().run()
