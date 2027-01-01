// Gives the portal connection an application id. Included by shell_linux_hotkeys_portal.h, after
// the D-Bus table and the portal names it uses.
#pragma once

// Tells the portal which application this is. A program started outside a sandbox or a systemd app
// scope has no id of its own, and GNOME refuses it global shortcuts without one. It has to be the
// connection's first portal call, and needs a desktop entry of the same name. Older portals have no
// registry, so a failure is left for the calls that follow to report.
static inline void sb_hk_portal_register_app(const SbDBusApi *a, SbDBusConn *conn) {
    SbDBusMsg *m = a->msg_new_method_call(
        SB_PORTAL_BUS_NAME, SB_PORTAL_OBJ_PATH, "org.freedesktop.host.portal.Registry", "Register");
    if (!m) return;
    const char *id = getenv("COMPASS_APP_ID");
    if (!id || !id[0]) id = "org.tunaos.compass";
    SbDBusMessageIter it, dict;
    a->iter_init_append(m, &it);
    if (!a->iter_append_basic(&it, SB_DBUS_TYPE_STRING, &id) ||
        !a->iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "{sv}", &dict) ||
        !a->iter_close_container(&it, &dict)) {
        a->msg_unref(m);
        return;
    }
    SbDBusError err;
    a->error_init(&err);
    // Long enough for the portal to be started by this call.
    SbDBusMsg *rep = a->conn_send_with_reply_and_block(conn, m, 2000, &err);
    a->msg_unref(m);
    if (rep) a->msg_unref(rep);
    a->error_free(&err);
}
