// Types into the GNOME session as a keyboard would, through Mutter's remote desktop service.
// Each argument is typed in turn; "Return" and "Escape" press that key, and "super+space" presses a
// shortcut.
const {Gio, GLib} = imports.gi;

const NAMED = {Return: 0xff0d, Escape: 0xff1b, space: 0x20, super: 0xffeb};
const call = (path, iface, method, params) => Gio.DBus.session.call_sync(
    'org.gnome.Mutter.RemoteDesktop', path, iface, method, params, null,
    Gio.DBusCallFlags.NONE, -1, null);

const [session] = call('/org/gnome/Mutter/RemoteDesktop', 'org.gnome.Mutter.RemoteDesktop',
    'CreateSession', null).deepUnpack();
const send = (method, params) =>
    call(session, 'org.gnome.Mutter.RemoteDesktop.Session', method, params);
send('Start', null);
GLib.usleep(500000);
// --hold keeps this session open, so the session has a keyboard the whole time, as a computer does.
if (ARGV[0] === '--hold') {
    for (const down of [true, false])
        send('NotifyKeyboardKeysym', new GLib.Variant('(ub)', [0xffe1, down]));
    new GLib.MainLoop(null, false).run();
}
for (const word of ARGV) {
    // A shortcut holds the first keys down while it presses the last.
    if (word.length > 1 && word.includes('+')) {
        const chord = word.split('+').map(name => NAMED[name] ?? name.codePointAt(0));
        for (const down of [true, false]) {
            for (const symbol of down ? chord : [...chord].reverse()) {
                send('NotifyKeyboardKeysym', new GLib.Variant('(ub)', [symbol, down]));
                GLib.usleep(40000);
            }
        }
        GLib.usleep(60000);
        continue;
    }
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
