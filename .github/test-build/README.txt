Compass test build (the new Compass, built on Switchblade)

Start
  1. Open a terminal in this folder.
  2. Run: ./compass.sh
     The first time, it may install the Compass GNOME extension and ask you to log out.
     Log back in and run it again.

If no window opens
  The window needs a Vulkan driver, and the TunaOS Yellowfin image has none.
  These two commands add one until your next restart:
    sudo bootc usr-overlay
    sudo dnf install mesa-vulkan-drivers
  Then run ./compass.sh again.

The keyboard shortcut
  The first time it starts, GNOME shows "Add Keyboard Shortcuts" with Super+Space.
  Press Add. Super+Space then opens and closes Compass. "Compass test build" also
  appears among your apps, which GNOME needs before it offers a shortcut.
  To change the key, open Settings > Apps > Compass test build.
  If GNOME does not ask, add one under Settings > Keyboard > View and Customize
  Shortcuts > Custom Shortcuts, with this folder's compass.sh --toggle as the command.

Stop
  Run: ./compass.sh stop
  Your usual Compass starts again the next time you open it, or at your next login.

Things to try
  - Search for an app and open it.
  - Open "Switch Window" and switch to a window.
  - Copy some text, then open "Clipboard" and choose it to paste it.

What to know
  - It starts fresh. The Flatpak Compass keeps its settings, extensions and history in its
    own sandbox, and this build does not read or change them.
  - Only for text: copied images and files do not show in clipboard history yet.
  - Windows cannot be minimized or quit from the window list yet.
  - It needs GNOME 50 or 51 for window switching and clipboard history.
  - To remove it, delete this folder and
    ~/.local/share/applications/org.tunaos.compass.TestBuild.desktop.
    Its data is in ~/.config/switchblade, ~/.config/compass and ~/.local/share/compass.

If something goes wrong, send compass.log from this folder.
