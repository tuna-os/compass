// Asks the desktop for a global shortcut the way the app does, and prints every answer.
// Argument: an app id to register first, or "-" for none.
const {Gio, GLib} = imports.gi;
const bus = Gio.DBus.session;
const PORTAL = 'org.freedesktop.portal.Desktop';
const PATH = '/org/freedesktop/portal/desktop';
const GS = 'org.freedesktop.portal.GlobalShortcuts';
const call = (iface, method, params) =>
    bus.call_sync(PORTAL, PATH, iface, method, params, null, Gio.DBusCallFlags.NONE, 30000, null);
const loop = new GLib.MainLoop(null, false);
const sender = bus.get_unique_name().slice(1).replace(/\./g, '_');

const appId = ARGV[0];
if (appId !== '-') {
    try {
        call('org.freedesktop.host.portal.Registry', 'Register', new GLib.Variant('(sa{sv})', [appId, {}]));
        print('registered', appId);
    } catch (e) {
        print('register failed:', e.message);
    }
}
try {
    print('version', call('org.freedesktop.DBus.Properties', 'Get',
        new GLib.Variant('(ss)', [GS, 'version'])).recursiveUnpack()[0]);
} catch (e) {
    print('no GlobalShortcuts:', e.message);
}

function request(token, method, params, then) {
    const path = `${PATH}/request/${sender}/${token}`;
    const id = bus.signal_subscribe(PORTAL, 'org.freedesktop.portal.Request', 'Response', path, null,
        Gio.DBusSignalFlags.NONE, (_c, _s, _p, _i, _n, args) => {
            bus.signal_unsubscribe(id);
            const [code, results] = args.recursiveUnpack();
            print(method, 'response', code, JSON.stringify(results));
            then(code, results);
        });
    try {
        call(GS, method, params);
    } catch (e) {
        print(method, 'failed:', e.message);
        loop.quit();
    }
}
const str = s => new GLib.Variant('s', s);
bus.signal_subscribe(PORTAL, GS, 'Activated', PATH, null, Gio.DBusSignalFlags.NONE,
    () => print('ACTIVATED'));
request('a1', 'CreateSession', new GLib.Variant('(a{sv})',
    [{handle_token: str('a1'), session_handle_token: str('s1')}]), (code, results) => {
    if (code !== 0) {
        loop.quit();
        return;
    }
    request('a2', 'BindShortcuts', new GLib.Variant('(oa(sa{sv})sa{sv})', [
        results.session_handle,
        [['sb-1', {description: str('Toggle Compass'), preferred_trigger: str('LOGO+space')}]],
        '',
        {handle_token: str('a2')},
    ]), () => print('bound, waiting for presses'));
});
GLib.timeout_add_seconds(GLib.PRIORITY_DEFAULT, 45, () => {
    loop.quit();
    return false;
});
loop.run();
