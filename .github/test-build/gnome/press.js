// Presses the button of the given name, wherever on screen it is, through the accessibility tree.
// Exits 1 when no such button is showing.
imports.gi.versions.Atspi = '2.0';
const {Atspi} = imports.gi;

function press(node, name, depth) {
    if (!node || depth > 40)
        return false;
    if (node.get_name() === name && node.get_role_name().includes('button') &&
        node.get_state_set().contains(Atspi.StateType.SHOWING))
        return node.get_action_iface()?.do_action(0) ?? false;
    for (let i = 0; i < node.get_child_count(); i++) {
        if (press(node.get_child_at_index(i), name, depth + 1))
            return true;
    }
    return false;
}

const desktop = Atspi.get_desktop(0);
for (let i = 0; i < desktop.get_child_count(); i++) {
    try {
        if (press(desktop.get_child_at_index(i), ARGV[0], 0))
            imports.system.exit(0);
    } catch (e) {
        print(e.message);
    }
}
imports.system.exit(1);
