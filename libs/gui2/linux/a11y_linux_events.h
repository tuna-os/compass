// AT-SPI2 D-Bus cache-item serialization, signal emission, and tree-diff events.
#pragma once

#include "a11y_linux_dbus.h"
#include "a11y_linux_tree.h"

#define SB_IFACE_ACCESSIBLE   "org.a11y.atspi.Accessible"
#define SB_IFACE_APPLICATION  "org.a11y.atspi.Application"
#define SB_IFACE_COMPONENT    "org.a11y.atspi.Component"
#define SB_IFACE_TEXT         "org.a11y.atspi.Text"
#define SB_IFACE_CACHE        "org.a11y.atspi.Cache"
#define SB_IFACE_SOCKET       "org.a11y.atspi.Socket"
#define SB_IFACE_EV_OBJECT    "org.a11y.atspi.Event.Object"
#define SB_IFACE_EV_WINDOW    "org.a11y.atspi.Event.Window"
#define SB_IFACE_PROPS        "org.freedesktop.DBus.Properties"
#define SB_IFACE_INTROSPECT   "org.freedesktop.DBus.Introspectable"
#define SB_IFACE_PEER         "org.freedesktop.DBus.Peer"

#define SB_ATSPI_CACHE_ITEM_SIG "((so)(so)(so)iiassusau)"

typedef struct SbA11yCtx {
    const SbDBusApi  *d;
    SbDBusConnection *conn;
    const char       *bus_name;
    const char       *desktop_bus;
    const char       *desktop_path;
    const SbA11yTree *tree;
    int32_t          *app_id;
    uint64_t          host;
} SbA11yCtx;

static inline void sb_a11y_parent_ref(const SbA11yCtx *c, uint32_t idx,
                                      const char **out_bus, char path_buf[SB_A11Y_PATH_BUF],
                                      const char **out_path) {
    if (idx == SB_A11Y_NONE) {
        if (c->desktop_path && c->desktop_path[0]) {
            *out_bus = c->desktop_bus ? c->desktop_bus : "";
            *out_path = c->desktop_path;
        } else {
            *out_bus = "";
            *out_path = SB_A11Y_NULL_PATH;
        }
        return;
    }
    const SbA11yNode *n = &c->tree->nodes[idx];
    *out_bus = c->bus_name;
    if (n->eff_parent == SB_A11Y_NONE) {
        *out_path = SB_A11Y_ROOT_PATH;
    } else {
        sb_a11y_node_path(c->tree->nodes[n->eff_parent].id, path_buf);
        *out_path = path_buf;
    }
}

static inline bool sb_a11y_append_ifaces(const SbDBusApi *d, SbDBusMessageIter *it,
                                         const SbA11yNode *n) {
    SbDBusMessageIter arr;
    if (!d->message_iter_open_container(it, SB_DBUS_TYPE_ARRAY, "s", &arr)) return false;
    bool ok = sb_dbus_append_str(d, &arr, SB_IFACE_ACCESSIBLE) &&
              sb_dbus_append_str(d, &arr, SB_IFACE_COMPONENT);
    if (ok && !n) ok = sb_dbus_append_str(d, &arr, SB_IFACE_APPLICATION);
    if (ok && n && sb_a11y_node_has_text(n)) ok = sb_dbus_append_str(d, &arr, SB_IFACE_TEXT);
    if (!ok) { d->message_iter_abandon_container(it, &arr); return false; }
    return d->message_iter_close_container(it, &arr) != 0;
}

static inline bool sb_a11y_append_states(const SbDBusApi *d, SbDBusMessageIter *it,
                                         const uint32_t words[2]) {
    SbDBusMessageIter arr;
    if (!d->message_iter_open_container(it, SB_DBUS_TYPE_ARRAY, "u", &arr)) return false;
    bool ok = d->message_iter_append_basic(&arr, SB_DBUS_TYPE_UINT32, &words[0]) != 0 &&
              d->message_iter_append_basic(&arr, SB_DBUS_TYPE_UINT32, &words[1]) != 0;
    if (!ok) { d->message_iter_abandon_container(it, &arr); return false; }
    return d->message_iter_close_container(it, &arr) != 0;
}

static inline const char *sb_a11y_obj_name(const SbA11yNode *n) {
    if (!n) return "Compass";
    return n->label ? n->label : "";
}

static inline bool sb_a11y_append_cache_item(const SbA11yCtx *c, SbDBusMessageIter *it,
                                             uint32_t idx) {
    const SbDBusApi *d = c->d;
    const SbA11yNode *n = (idx == SB_A11Y_NONE) ? NULL : &c->tree->nodes[idx];
    char self_buf[SB_A11Y_PATH_BUF], par_buf[SB_A11Y_PATH_BUF];
    sb_a11y_node_path(n ? n->id : 0uLL, self_buf);
    const char *pbus = "", *ppath = SB_A11Y_NULL_PATH;
    sb_a11y_parent_ref(c, idx, &pbus, par_buf, &ppath);

    int32_t idx_in_parent = n ? n->index_in_parent : -1;
    int32_t child_count = n ? (int32_t)n->child_count : (int32_t)c->tree->root_count;
    uint32_t role = n ? sb_a11y_atspi_role(n->role) : SB_ATSPI_ROLE_APPLICATION;
    bool focused = n ? (c->tree->focus_id == n->id) : (c->tree->focus_id != 0uLL);
    uint32_t states[2];
    sb_a11y_node_states(n, focused, states);

    SbDBusMessageIter st;
    if (!d->message_iter_open_container(it, SB_DBUS_TYPE_STRUCT, NULL, &st)) return false;
    bool ok = sb_dbus_append_ref(d, &st, c->bus_name, self_buf) &&
              sb_dbus_append_ref(d, &st, c->bus_name, SB_A11Y_ROOT_PATH) &&
              sb_dbus_append_ref(d, &st, pbus, ppath) &&
              d->message_iter_append_basic(&st, SB_DBUS_TYPE_INT32, &idx_in_parent) != 0 &&
              d->message_iter_append_basic(&st, SB_DBUS_TYPE_INT32, &child_count) != 0 &&
              sb_a11y_append_ifaces(d, &st, n) &&
              sb_dbus_append_str(d, &st, sb_a11y_obj_name(n)) &&
              d->message_iter_append_basic(&st, SB_DBUS_TYPE_UINT32, &role) != 0 &&
              sb_dbus_append_str(d, &st, "") &&
              sb_a11y_append_states(d, &st, states);
    if (!ok) { d->message_iter_abandon_container(it, &st); return false; }
    return d->message_iter_close_container(it, &st) != 0;
}

static inline void sb_a11y_emit_ev_i32(const SbA11yCtx *c, const char *path, const char *iface,
                                       const char *member, const char *kind,
                                       int32_t d1, int32_t d2, int32_t v) {
    const SbDBusApi *d = c->d;
    SbDBusMessage *sig = d->message_new_signal(path, iface, member);
    if (!sig) return;
    SbDBusMessageIter it;
    d->message_iter_init_append(sig, &it);
    if (sb_dbus_append_str(d, &it, kind) &&
        d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &d1) &&
        d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &d2) &&
        sb_dbus_append_var_i32(d, &it, v) &&
        sb_dbus_append_empty_sv(d, &it)) {
        sb_dbus_send_and_unref(d, c->conn, sig);
    } else {
        d->message_unref(sig);
    }
}

static inline void sb_a11y_emit_ev_str(const SbA11yCtx *c, const char *path, const char *iface,
                                       const char *member, const char *kind,
                                       int32_t d1, int32_t d2, const char *v) {
    const SbDBusApi *d = c->d;
    SbDBusMessage *sig = d->message_new_signal(path, iface, member);
    if (!sig) return;
    SbDBusMessageIter it;
    d->message_iter_init_append(sig, &it);
    if (sb_dbus_append_str(d, &it, kind) &&
        d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &d1) &&
        d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &d2) &&
        sb_dbus_append_var_str(d, &it, v) &&
        sb_dbus_append_empty_sv(d, &it)) {
        sb_dbus_send_and_unref(d, c->conn, sig);
    } else {
        d->message_unref(sig);
    }
}

static inline void sb_a11y_emit_ev_ref(const SbA11yCtx *c, const char *path, const char *member,
                                       const char *kind, int32_t d1, const char *ref_path) {
    const SbDBusApi *d = c->d;
    SbDBusMessage *sig = d->message_new_signal(path, SB_IFACE_EV_OBJECT, member);
    if (!sig) return;
    int32_t d2 = 0;
    SbDBusMessageIter it;
    d->message_iter_init_append(sig, &it);
    if (sb_dbus_append_str(d, &it, kind) &&
        d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &d1) &&
        d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &d2) &&
        sb_dbus_append_var_ref(d, &it, c->bus_name, ref_path) &&
        sb_dbus_append_empty_sv(d, &it)) {
        sb_dbus_send_and_unref(d, c->conn, sig);
    } else {
        d->message_unref(sig);
    }
}

static inline void sb_a11y_emit_announcement(const SbA11yCtx *c, const char *text, bool polite) {
    int32_t prio = polite ? SB_ATSPI_LIVE_POLITE : SB_ATSPI_LIVE_ASSERTIVE;
    sb_a11y_emit_ev_str(c, SB_A11Y_ROOT_PATH, SB_IFACE_EV_OBJECT, "Announcement",
                        "", prio, 0, text);
}

static inline void sb_a11y_emit_cache_add(const SbA11yCtx *c, uint32_t idx) {
    const SbDBusApi *d = c->d;
    SbDBusMessage *sig = d->message_new_signal(SB_A11Y_CACHE_PATH, SB_IFACE_CACHE, "AddAccessible");
    if (!sig) return;
    SbDBusMessageIter it;
    d->message_iter_init_append(sig, &it);
    if (sb_a11y_append_cache_item(c, &it, idx)) sb_dbus_send_and_unref(d, c->conn, sig);
    else d->message_unref(sig);
}

static inline void sb_a11y_emit_cache_remove(const SbA11yCtx *c, uint64_t id) {
    const SbDBusApi *d = c->d;
    char p[SB_A11Y_PATH_BUF];
    sb_a11y_node_path(id, p);
    SbDBusMessage *sig = d->message_new_signal(SB_A11Y_CACHE_PATH, SB_IFACE_CACHE, "RemoveAccessible");
    if (!sig) return;
    SbDBusMessageIter it;
    d->message_iter_init_append(sig, &it);
    if (sb_dbus_append_ref(d, &it, c->bus_name, p)) sb_dbus_send_and_unref(d, c->conn, sig);
    else d->message_unref(sig);
}

static inline void sb_a11y_emit_diff(const SbA11yCtx *c, const SbA11yTree *prev) {
    const SbA11yTree *curr = c->tree;
    char pbuf[SB_A11Y_PATH_BUF], parbuf[SB_A11Y_PATH_BUF];

    // 1. Removals
    for (uint32_t i = 0; i < prev->count; i++) {
        const SbA11yNode *on = &prev->nodes[i];
        if (sb_a11y_tree_find(curr, on->id) != SB_A11Y_NONE) continue;
        sb_a11y_node_path(on->id, pbuf);
        uint64_t pid = (on->eff_parent == SB_A11Y_NONE) ? 0uLL : prev->nodes[on->eff_parent].id;
        if (pid == 0uLL || sb_a11y_tree_find(curr, pid) != SB_A11Y_NONE) {
            sb_a11y_node_path(pid, parbuf);
            sb_a11y_emit_ev_ref(c, parbuf, "ChildrenChanged", "remove", on->index_in_parent, pbuf);
        }
        sb_a11y_emit_cache_remove(c, on->id);
    }

    // 2. Additions and property/state/text changes
    for (uint32_t i = 0; i < curr->count; i++) {
        const SbA11yNode *nn = &curr->nodes[i];
        uint32_t oi = sb_a11y_tree_find(prev, nn->id);
        sb_a11y_node_path(nn->id, pbuf);
        if (oi == SB_A11Y_NONE) {
            sb_a11y_emit_cache_add(c, i);
            uint64_t pid = (nn->eff_parent == SB_A11Y_NONE) ? 0uLL : curr->nodes[nn->eff_parent].id;
            sb_a11y_node_path(pid, parbuf);
            sb_a11y_emit_ev_ref(c, parbuf, "ChildrenChanged", "add", nn->index_in_parent, pbuf);
            continue;
        }
        const SbA11yNode *on = &prev->nodes[oi];
        if (on->label_len != nn->label_len || strcmp(on->label, nn->label) != 0) {
            sb_a11y_emit_ev_str(c, pbuf, SB_IFACE_EV_OBJECT, "PropertyChange",
                                "accessible-name", 0, 0, nn->label);
        }
        if (on->value_len != nn->value_len || strcmp(on->value, nn->value) != 0) {
            sb_a11y_emit_ev_str(c, pbuf, SB_IFACE_EV_OBJECT, "PropertyChange",
                                "accessible-value", 0, 0, nn->value);
        }
        if (sb_a11y_node_has_text(on) || sb_a11y_node_has_text(nn)) {
            size_t otl = 0, ntl = 0;
            const char *ot = sb_a11y_node_text(on, &otl);
            const char *nt = sb_a11y_node_text(nn, &ntl);
            if (otl != ntl || strcmp(ot, nt) != 0) {
                if (otl > 0) {
                    sb_a11y_emit_ev_str(c, pbuf, SB_IFACE_EV_OBJECT, "TextChanged",
                                        "delete", 0, sb_a11y_utf8_cp_count(ot, otl), ot);
                }
                if (ntl > 0) {
                    sb_a11y_emit_ev_str(c, pbuf, SB_IFACE_EV_OBJECT, "TextChanged",
                                        "insert", 0, sb_a11y_utf8_cp_count(nt, ntl), nt);
                }
            }
        }
        uint8_t diff = (uint8_t)(on->flags ^ nn->flags);
        if (diff & UI_A11Y_FLAG_SELECTED) {
            sb_a11y_emit_ev_i32(c, pbuf, SB_IFACE_EV_OBJECT, "StateChanged",
                                "selected", (nn->flags & UI_A11Y_FLAG_SELECTED) ? 1 : 0, 0, 0);
        }
        if (diff & UI_A11Y_FLAG_CHECKED) {
            sb_a11y_emit_ev_i32(c, pbuf, SB_IFACE_EV_OBJECT, "StateChanged",
                                "checked", (nn->flags & UI_A11Y_FLAG_CHECKED) ? 1 : 0, 0, 0);
        }
        if (diff & UI_A11Y_FLAG_EXPANDED) {
            sb_a11y_emit_ev_i32(c, pbuf, SB_IFACE_EV_OBJECT, "StateChanged",
                                "expanded", (nn->flags & UI_A11Y_FLAG_EXPANDED) ? 1 : 0, 0, 0);
        }
        if (diff & UI_A11Y_FLAG_DISABLED) {
            int32_t en = (nn->flags & UI_A11Y_FLAG_DISABLED) ? 0 : 1;
            sb_a11y_emit_ev_i32(c, pbuf, SB_IFACE_EV_OBJECT, "StateChanged", "enabled", en, 0, 0);
            sb_a11y_emit_ev_i32(c, pbuf, SB_IFACE_EV_OBJECT, "StateChanged", "sensitive", en, 0, 0);
        }
    }

    // 3. Focus and window activation transitions
    if (prev->focus_id != curr->focus_id) {
        if (prev->focus_id == 0uLL && curr->focus_id != 0uLL) {
            sb_a11y_emit_ev_i32(c, SB_A11Y_ROOT_PATH, SB_IFACE_EV_WINDOW, "Activate", "", 0, 0, 0);
        }
        if (prev->focus_id != 0uLL && sb_a11y_tree_find(curr, prev->focus_id) != SB_A11Y_NONE) {
            sb_a11y_node_path(prev->focus_id, pbuf);
            sb_a11y_emit_ev_i32(c, pbuf, SB_IFACE_EV_OBJECT, "StateChanged", "focused", 0, 0, 0);
        }
        if (curr->focus_id != 0uLL) {
            sb_a11y_node_path(curr->focus_id, pbuf);
            sb_a11y_emit_ev_i32(c, pbuf, SB_IFACE_EV_OBJECT, "StateChanged", "focused", 1, 0, 0);
        } else if (prev->focus_id != 0uLL) {
            sb_a11y_emit_ev_i32(c, SB_A11Y_ROOT_PATH, SB_IFACE_EV_WINDOW, "Deactivate", "", 0, 0, 0);
        }
    }
}
