// Prints the windows our GNOME extension reports, one per line: id, focused, class, title.
const {Gio} = imports.gi;

const [windows] = Gio.DBus.session.call_sync(
    'org.gnome.Shell', '/org/tunaos/compass/Shell/Windows',
    'org.tunaos.compass.Shell.Windows', 'ListWindows', null, null,
    Gio.DBusCallFlags.NONE, -1, null).recursiveUnpack();
for (const w of windows)
    print([w.id, w.focused ? 'focused' : '-', w.wm_class, w.title].join('\t'));
