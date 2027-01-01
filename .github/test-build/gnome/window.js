// A real GTK window with a text box. Arguments: a short tag, the title, and optionally a file
// that receives the text box's contents as they change.
imports.gi.versions.Gtk = '4.0';
const {Gtk, Gio, GLib} = imports.gi;

const [tag, title, file] = ARGV;
const app = new Gtk.Application({
    application_id: `org.tunaos.test.${tag}`,
    flags: Gio.ApplicationFlags.NON_UNIQUE,
});
app.connect('activate', () => {
    const window = new Gtk.ApplicationWindow({application: app, title});
    const entry = new Gtk.Entry();
    if (file)
        entry.connect('changed', () => GLib.file_set_contents(file, entry.text));
    window.set_child(entry);
    window.set_default_size(500, 300);
    window.present();
    entry.grab_focus();
});
app.run([]);
