// Prints what is on screen, from the accessibility tree: dialogs and their buttons.
imports.gi.versions.Atspi = '2.0';
const {Atspi} = imports.gi;
const desktop = Atspi.get_desktop(0);
function walk(node, depth, out) {
    if (!node || depth > 40 || out.length > 200)
        return;
    const role = node.get_role_name();
    const name = node.get_name() ?? '';
    const showing = node.get_state_set().contains(Atspi.StateType.SHOWING);
    // An argument presses the button of that name.
    if (showing && name === ARGV[0] && role.includes('button')) {
        print('pressing', role, name, node.get_action_iface()?.do_action(0));
        return;
    }
    if (showing && (name || role === 'dialog'))
        out.push(`${'  '.repeat(depth)}${role}: ${name}`);
    for (let i = 0; i < node.get_child_count(); i++)
        walk(node.get_child_at_index(i), depth + 1, out);
}
for (let i = 0; i < desktop.get_child_count(); i++) {
    const app = desktop.get_child_at_index(i);
    const out = [];
    try {
        walk(app, 0, out);
    } catch (e) {
        out.push(e.message);
    }
    if (!ARGV[0])
        print(out.join('\n'));
}
