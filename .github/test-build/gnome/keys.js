// Types into the GNOME session as a keyboard would, through Mutter's remote desktop service.
// Each argument is typed in turn; "Return" and "Escape" press that key.
const {Gio, GLib} = imports.gi;

const NAMED = {Return: 0xff0d, Escape: 0xff1b};
const call = (path, iface, method, params) => Gio.DBus.session.call_sync(
    'org.gnome.Mutter.RemoteDesktop', path, iface, method, params, null,
    Gio.DBusCallFlags.NONE, -1, null);

const [session] = call('/org/gnome/Mutter/RemoteDesktop', 'org.gnome.Mutter.RemoteDesktop',
    'CreateSession', null).deepUnpack();
const send = (method, params) =>
    call(session, 'org.gnome.Mutter.RemoteDesktop.Session', method, params);
send('Start', null);
GLib.usleep(500000);
for (const word of ARGV) {
    const symbols = word in NAMED ? [NAMED[word]] : [...word].map(c => c.codePointAt(0));
    for (const symbol of symbols) {
        send('NotifyKeyboardKeysym', new GLib.Variant('(ub)', [symbol, true]));
        GLib.usleep(20000);
        send('NotifyKeyboardKeysym', new GLib.Variant('(ub)', [symbol, false]));
        GLib.usleep(60000);
    }
}
GLib.usleep(300000);
send('Stop', null);
