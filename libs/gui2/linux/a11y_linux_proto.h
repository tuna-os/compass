// AT-SPI2 D-Bus method-call dispatch (Cache, Accessible, Application, Component, Text, Properties, Introspectable).
#pragma once

#include "a11y_linux_events.h"

static inline void sb_a11y_handle_cache(const SbA11yCtx *c, SbDBusMessage *msg,
                                        const char *iface, const char *member) {
    const SbDBusApi *d = c->d;
    if (strcmp(iface, SB_IFACE_CACHE) == 0 && strcmp(member, "GetItems") == 0) {
        SbDBusMessage *rep = d->message_new_method_return(msg);
        if (!rep) return;
        SbDBusMessageIter it, arr;
        d->message_iter_init_append(rep, &it);
        if (!d->message_iter_open_container(&it, SB_DBUS_TYPE_ARRAY, SB_ATSPI_CACHE_ITEM_SIG, &arr)) {
            d->message_unref(rep);
            return;
        }
        bool ok = sb_a11y_append_cache_item(c, &arr, SB_A11Y_NONE);
        for (uint32_t i = 0; ok && i < c->tree->count; i++) {
            ok = sb_a11y_append_cache_item(c, &arr, i);
        }
        if (!ok) { d->message_iter_abandon_container(&it, &arr); d->message_unref(rep); return; }
        (void)d->message_iter_close_container(&it, &arr);
        sb_dbus_send_and_unref(d, c->conn, rep);
        return;
    }
    if (strcmp(iface, SB_IFACE_INTROSPECT) == 0 && strcmp(member, "Introspect") == 0) {
        static const char *xml =
            "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" "
            "\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n"
            "<node>"
            "<interface name=\"org.a11y.atspi.Cache\">"
            "<property name=\"version\" type=\"u\" access=\"read\"/>"
            "<method name=\"GetItems\"><arg direction=\"out\" type=\"a((so)(so)(so)iiassusau)\"/></method>"
            "<signal name=\"AddAccessible\"><arg type=\"((so)(so)(so)iiassusau)\"/></signal>"
            "<signal name=\"RemoveAccessible\"><arg type=\"(so)\"/></signal>"
            "</interface>"
            "<interface name=\"org.freedesktop.DBus.Properties\"/>"
            "<interface name=\"org.freedesktop.DBus.Introspectable\"/>"
            "</node>";
        SbDBusMessage *rep = d->message_new_method_return(msg);
        if (!rep) return;
        SbDBusMessageIter it;
        d->message_iter_init_append(rep, &it);
        if (sb_dbus_append_str(d, &it, xml)) sb_dbus_send_and_unref(d, c->conn, rep);
        else d->message_unref(rep);
        return;
    }
    if (strcmp(iface, SB_IFACE_PROPS) == 0 && strcmp(member, "Get") == 0) {
        SbDBusMessageIter args;
        const char *pi = NULL, *pn = NULL;
        if (d->message_iter_init(msg, &args) &&
            d->message_iter_get_arg_type(&args) == SB_DBUS_TYPE_STRING) {
            d->message_iter_get_basic(&args, &pi);
            if (d->message_iter_next(&args) && d->message_iter_get_arg_type(&args) == SB_DBUS_TYPE_STRING) {
                d->message_iter_get_basic(&args, &pn);
            }
        }
        if (pi && pn && strcmp(pi, SB_IFACE_CACHE) == 0 && strcmp(pn, "version") == 0) {
            SbDBusMessage *rep = d->message_new_method_return(msg);
            if (!rep) return;
            SbDBusMessageIter it;
            d->message_iter_init_append(rep, &it);
            if (sb_dbus_append_var_u32(d, &it, 1u)) sb_dbus_send_and_unref(d, c->conn, rep);
            else d->message_unref(rep);
            return;
        }
        sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_PROP, "Unknown property");
        return;
    }
    if (strcmp(iface, SB_IFACE_PROPS) == 0 && strcmp(member, "GetAll") == 0) {
        SbDBusMessage *rep = d->message_new_method_return(msg);
        if (!rep) return;
        SbDBusMessageIter it, arr;
        d->message_iter_init_append(rep, &it);
        if (d->message_iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "{sv}", &arr) &&
            sb_dbus_append_dict_sv_u32(d, &arr, "version", 1u) &&
            d->message_iter_close_container(&it, &arr)) {
            sb_dbus_send_and_unref(d, c->conn, rep);
        } else {
            d->message_unref(rep);
        }
        return;
    }
    sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_METHOD, "Unknown cache method");
}

static inline bool sb_a11y_append_prop(const SbA11yCtx *c, uint32_t idx, const char *iface,
                                       const char *prop, SbDBusMessageIter *it) {
    const SbDBusApi *d = c->d;
    const SbA11yNode *n = (idx == SB_A11Y_NONE) ? NULL : &c->tree->nodes[idx];
    if (strcmp(iface, SB_IFACE_ACCESSIBLE) == 0) {
        if (strcmp(prop, "Name") == 0) return sb_dbus_append_var_str(d, it, sb_a11y_obj_name(n));
        if (strcmp(prop, "Description") == 0) return sb_dbus_append_var_str(d, it, "");
        if (strcmp(prop, "Locale") == 0) return sb_dbus_append_var_str(d, it, "");
        if (strcmp(prop, "AccessibleId") == 0) return sb_dbus_append_var_str(d, it, "");
        if (strcmp(prop, "HelpText") == 0) return sb_dbus_append_var_str(d, it, "");
        if (strcmp(prop, "version") == 0) return sb_dbus_append_var_u32(d, it, 1u);
        if (strcmp(prop, "ChildCount") == 0) {
            int32_t cc = n ? (int32_t)n->child_count : (int32_t)c->tree->root_count;
            return sb_dbus_append_var_i32(d, it, cc);
        }
        if (strcmp(prop, "Parent") == 0) {
            char pbuf[SB_A11Y_PATH_BUF];
            const char *pb = "", *pp = SB_A11Y_NULL_PATH;
            sb_a11y_parent_ref(c, idx, &pb, pbuf, &pp);
            return sb_dbus_append_var_ref(d, it, pb, pp);
        }
    } else if (!n && strcmp(iface, SB_IFACE_APPLICATION) == 0) {
        if (strcmp(prop, "ToolkitName") == 0) return sb_dbus_append_var_str(d, it, "Compass");
        if (strcmp(prop, "Version") == 0) return sb_dbus_append_var_str(d, it, "1.0");
        if (strcmp(prop, "ToolkitVersion") == 0) return sb_dbus_append_var_str(d, it, "1.0");
        if (strcmp(prop, "AtspiVersion") == 0) return sb_dbus_append_var_str(d, it, "2.1");
        if (strcmp(prop, "InterfaceVersion") == 0) return sb_dbus_append_var_u32(d, it, 1u);
        if (strcmp(prop, "Id") == 0) return sb_dbus_append_var_i32(d, it, *c->app_id);
    } else if (n && sb_a11y_node_has_text(n) && strcmp(iface, SB_IFACE_TEXT) == 0) {
        size_t tl = 0;
        const char *tx = sb_a11y_node_text(n, &tl);
        int32_t cnt = sb_a11y_utf8_cp_count(tx, tl);
        if (strcmp(prop, "CharacterCount") == 0) return sb_dbus_append_var_i32(d, it, cnt);
        if (strcmp(prop, "CaretOffset") == 0) {
            return sb_dbus_append_var_i32(d, it, n->role == UI_A11Y_ROLE_TEXT_FIELD ? cnt : 0);
        }
        if (strcmp(prop, "version") == 0) return sb_dbus_append_var_u32(d, it, 1u);
    } else if (strcmp(iface, SB_IFACE_COMPONENT) == 0 && strcmp(prop, "version") == 0) {
        return sb_dbus_append_var_u32(d, it, 1u);
    }
    return false;
}

static inline void sb_a11y_handle_props(const SbA11yCtx *c, uint32_t idx,
                                        SbDBusMessage *msg, const char *member) {
    const SbDBusApi *d = c->d;
    const SbA11yNode *n = (idx == SB_A11Y_NONE) ? NULL : &c->tree->nodes[idx];
    SbDBusMessageIter args;
    if (!d->message_iter_init(msg, &args) ||
        d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_STRING) {
        sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected interface string");
        return;
    }
    const char *pi = NULL;
    d->message_iter_get_basic(&args, &pi);
    if (!pi) pi = "";

    if (strcmp(member, "Get") == 0) {
        if (!d->message_iter_next(&args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_STRING) {
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected property string");
            return;
        }
        const char *pn = NULL;
        d->message_iter_get_basic(&args, &pn);
        SbDBusMessage *rep = d->message_new_method_return(msg);
        if (!rep) return;
        SbDBusMessageIter it;
        d->message_iter_init_append(rep, &it);
        if (pn && sb_a11y_append_prop(c, idx, pi, pn, &it)) {
            sb_dbus_send_and_unref(d, c->conn, rep);
        } else {
            d->message_unref(rep);
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_PROP, "Unknown property");
        }
        return;
    }
    if (strcmp(member, "Set") == 0) {
        if (!d->message_iter_next(&args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_STRING) {
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected property string");
            return;
        }
        const char *pn = NULL;
        d->message_iter_get_basic(&args, &pn);
        if (!n && pn && strcmp(pi, SB_IFACE_APPLICATION) == 0 && strcmp(pn, "Id") == 0) {
            if (d->message_iter_next(&args) && d->message_iter_get_arg_type(&args) == SB_DBUS_TYPE_VARIANT) {
                SbDBusMessageIter v;
                d->message_iter_recurse(&args, &v);
                if (d->message_iter_get_arg_type(&v) == SB_DBUS_TYPE_INT32) {
                    int32_t id = 0;
                    d->message_iter_get_basic(&v, &id);
                    *c->app_id = id;
                    sb_dbus_send_and_unref(d, c->conn, d->message_new_method_return(msg));
                    return;
                }
            }
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected int32 variant");
            return;
        }
        sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_PROP_READ_ONLY, "Property is read-only");
        return;
    }
    if (strcmp(member, "GetAll") == 0) {
        SbDBusMessage *rep = d->message_new_method_return(msg);
        if (!rep) return;
        SbDBusMessageIter it, arr;
        d->message_iter_init_append(rep, &it);
        if (!d->message_iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "{sv}", &arr)) {
            d->message_unref(rep);
            return;
        }
        bool all = (pi[0] == '\0'), ok = true;
        if (all || strcmp(pi, SB_IFACE_ACCESSIBLE) == 0) {
            char pbuf[SB_A11Y_PATH_BUF];
            const char *pb = "", *pp = SB_A11Y_NULL_PATH;
            sb_a11y_parent_ref(c, idx, &pb, pbuf, &pp);
            int32_t cc = n ? (int32_t)n->child_count : (int32_t)c->tree->root_count;
            ok = sb_dbus_append_dict_sv_str(d, &arr, "Name", sb_a11y_obj_name(n)) &&
                 sb_dbus_append_dict_sv_str(d, &arr, "Description", "") &&
                 sb_dbus_append_dict_sv_ref(d, &arr, "Parent", pb, pp) &&
                 sb_dbus_append_dict_sv_i32(d, &arr, "ChildCount", cc) &&
                 sb_dbus_append_dict_sv_str(d, &arr, "Locale", "") &&
                 sb_dbus_append_dict_sv_u32(d, &arr, "version", 1u);
        }
        if (ok && !n && (all || strcmp(pi, SB_IFACE_APPLICATION) == 0)) {
            ok = sb_dbus_append_dict_sv_str(d, &arr, "ToolkitName", "Compass") &&
                 sb_dbus_append_dict_sv_str(d, &arr, "Version", "1.0") &&
                 sb_dbus_append_dict_sv_str(d, &arr, "ToolkitVersion", "1.0") &&
                 sb_dbus_append_dict_sv_str(d, &arr, "AtspiVersion", "2.1") &&
                 sb_dbus_append_dict_sv_i32(d, &arr, "Id", *c->app_id);
        }
        if (ok && n && sb_a11y_node_has_text(n) && (all || strcmp(pi, SB_IFACE_TEXT) == 0)) {
            size_t tl = 0;
            const char *tx = sb_a11y_node_text(n, &tl);
            int32_t cnt = sb_a11y_utf8_cp_count(tx, tl);
            ok = sb_dbus_append_dict_sv_i32(d, &arr, "CharacterCount", cnt) &&
                 sb_dbus_append_dict_sv_i32(d, &arr, "CaretOffset",
                                            n->role == UI_A11Y_ROLE_TEXT_FIELD ? cnt : 0);
        }
        if (!ok) { d->message_iter_abandon_container(&it, &arr); d->message_unref(rep); return; }
        (void)d->message_iter_close_container(&it, &arr);
        sb_dbus_send_and_unref(d, c->conn, rep);
        return;
    }
    sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_METHOD, "Unknown Properties method");
}

static inline void sb_a11y_handle_accessible(const SbA11yCtx *c, uint32_t idx,
                                             SbDBusMessage *msg, const char *member) {
    const SbDBusApi *d = c->d;
    const SbA11yNode *n = (idx == SB_A11Y_NONE) ? NULL : &c->tree->nodes[idx];
    const uint32_t *kids = n ? n->children : c->tree->roots;
    uint32_t kcnt = n ? n->child_count : c->tree->root_count;
    uint32_t role = n ? sb_a11y_atspi_role(n->role) : SB_ATSPI_ROLE_APPLICATION;
    SbDBusMessage *rep = d->message_new_method_return(msg);
    if (!rep) return;
    SbDBusMessageIter it;
    d->message_iter_init_append(rep, &it);
    bool ok = false;

    if (strcmp(member, "GetChildAtIndex") == 0) {
        SbDBusMessageIter args;
        int32_t ci = -1;
        if (!d->message_iter_init(msg, &args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_INT32) {
            d->message_unref(rep);
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected int32 index");
            return;
        }
        d->message_iter_get_basic(&args, &ci);
        if (ci >= 0 && (uint32_t)ci < kcnt) {
            char buf[SB_A11Y_PATH_BUF];
            sb_a11y_node_path(c->tree->nodes[kids[ci]].id, buf);
            ok = sb_dbus_append_ref(d, &it, c->bus_name, buf);
        } else {
            ok = sb_dbus_append_ref(d, &it, "", SB_A11Y_NULL_PATH);
        }
    } else if (strcmp(member, "GetChildren") == 0) {
        SbDBusMessageIter arr;
        if (d->message_iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "(so)", &arr)) {
            ok = true;
            for (uint32_t i = 0; ok && i < kcnt; i++) {
                char buf[SB_A11Y_PATH_BUF];
                sb_a11y_node_path(c->tree->nodes[kids[i]].id, buf);
                ok = sb_dbus_append_ref(d, &arr, c->bus_name, buf);
            }
            if (ok) ok = d->message_iter_close_container(&it, &arr) != 0;
            else d->message_iter_abandon_container(&it, &arr);
        }
    } else if (strcmp(member, "GetIndexInParent") == 0) {
        int32_t ip = n ? n->index_in_parent : -1;
        ok = d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &ip) != 0;
    } else if (strcmp(member, "GetRole") == 0) {
        ok = d->message_iter_append_basic(&it, SB_DBUS_TYPE_UINT32, &role) != 0;
    } else if (strcmp(member, "GetRoleName") == 0 || strcmp(member, "GetLocalizedRoleName") == 0) {
        ok = sb_dbus_append_str(d, &it, sb_a11y_role_name(role));
    } else if (strcmp(member, "GetState") == 0) {
        uint32_t st[2];
        bool focused = n ? (c->tree->focus_id == n->id) : (c->tree->focus_id != 0uLL);
        sb_a11y_node_states(n, focused, st);
        ok = sb_a11y_append_states(d, &it, st);
    } else if (strcmp(member, "GetAttributes") == 0) {
        SbDBusMessageIter arr;
        if (d->message_iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "{ss}", &arr)) {
            ok = true;
            if (n && n->pos_in_set > 0u && n->set_size > 0u) {
                char ps[16], ss[16];
                snprintf(ps, sizeof(ps), "%u", n->pos_in_set);
                snprintf(ss, sizeof(ss), "%u", n->set_size);
                ok = sb_dbus_append_dict_ss(d, &arr, "posinset", ps) &&
                     sb_dbus_append_dict_ss(d, &arr, "setsize", ss);
            }
            if (ok && n && n->role == UI_A11Y_ROLE_TEXT_FIELD && !(n->flags & UI_A11Y_FLAG_DISABLED)) {
                ok = sb_dbus_append_dict_ss(d, &arr, "editable", "true");
            }
            if (ok) ok = d->message_iter_close_container(&it, &arr) != 0;
            else d->message_iter_abandon_container(&it, &arr);
        }
    } else if (strcmp(member, "GetApplication") == 0) {
        ok = sb_dbus_append_ref(d, &it, c->bus_name, SB_A11Y_ROOT_PATH);
    } else if (strcmp(member, "GetInterfaces") == 0) {
        ok = sb_a11y_append_ifaces(d, &it, n);
    } else if (strcmp(member, "GetRelationSet") == 0) {
        SbDBusMessageIter arr;
        if (d->message_iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "(ua(so))", &arr)) {
            ok = d->message_iter_close_container(&it, &arr) != 0;
        }
    } else {
        d->message_unref(rep);
        sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_METHOD, "Unknown Accessible method");
        return;
    }
    if (ok) sb_dbus_send_and_unref(d, c->conn, rep);
    else d->message_unref(rep);
}

static inline void sb_a11y_handle_component(const SbA11yCtx *c, uint32_t idx,
                                            SbDBusMessage *msg, const char *member) {
    const SbDBusApi *d = c->d;
    const SbA11yNode *n = (idx == SB_A11Y_NONE) ? NULL : &c->tree->nodes[idx];
    SbDBusMessage *rep = d->message_new_method_return(msg);
    if (!rep) return;
    SbDBusMessageIter it, args;
    d->message_iter_init_append(rep, &it);
    bool ok = false;

    if (strcmp(member, "GetExtents") == 0 || strcmp(member, "GetPosition") == 0) {
        uint32_t ct = SB_ATSPI_COORD_WINDOW;
        if (d->message_iter_init(msg, &args) && d->message_iter_get_arg_type(&args) == SB_DBUS_TYPE_UINT32) {
            d->message_iter_get_basic(&args, &ct);
        }
        int32_t x = 0, y = 0, w = 0, h = 0;
        sb_a11y_tree_extents(c->tree, idx, ct, &x, &y, &w, &h);
        if (strcmp(member, "GetExtents") == 0) {
            SbDBusMessageIter st;
            if (d->message_iter_open_container(&it, SB_DBUS_TYPE_STRUCT, NULL, &st)) {
                ok = d->message_iter_append_basic(&st, SB_DBUS_TYPE_INT32, &x) &&
                     d->message_iter_append_basic(&st, SB_DBUS_TYPE_INT32, &y) &&
                     d->message_iter_append_basic(&st, SB_DBUS_TYPE_INT32, &w) &&
                     d->message_iter_append_basic(&st, SB_DBUS_TYPE_INT32, &h);
                if (ok) ok = d->message_iter_close_container(&it, &st) != 0;
                else d->message_iter_abandon_container(&it, &st);
            }
        } else {
            ok = d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &x) &&
                 d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &y);
        }
    } else if (strcmp(member, "GetSize") == 0) {
        int32_t x = 0, y = 0, w = 0, h = 0;
        sb_a11y_tree_extents(c->tree, idx, SB_ATSPI_COORD_PARENT, &x, &y, &w, &h);
        ok = d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &w) &&
             d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &h);
    } else if (strcmp(member, "GetLayer") == 0) {
        uint32_t layer = !n ? SB_ATSPI_LAYER_WINDOW
                            : (n->role == UI_A11Y_ROLE_DIALOG ? SB_ATSPI_LAYER_POPUP : SB_ATSPI_LAYER_WIDGET);
        ok = d->message_iter_append_basic(&it, SB_DBUS_TYPE_UINT32, &layer) != 0;
    } else if (strcmp(member, "Contains") == 0) {
        int32_t px = 0, py = 0;
        uint32_t ct = SB_ATSPI_COORD_WINDOW;
        if (!d->message_iter_init(msg, &args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_INT32) {
            d->message_unref(rep);
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected (iiu)");
            return;
        }
        d->message_iter_get_basic(&args, &px);
        if (!d->message_iter_next(&args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_INT32) {
            d->message_unref(rep);
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected (iiu)");
            return;
        }
        d->message_iter_get_basic(&args, &py);
        if (d->message_iter_next(&args) && d->message_iter_get_arg_type(&args) == SB_DBUS_TYPE_UINT32) {
            d->message_iter_get_basic(&args, &ct);
        }
        int32_t x = 0, y = 0, w = 0, h = 0;
        sb_a11y_tree_extents(c->tree, idx, ct, &x, &y, &w, &h);
        sb_dbus_bool_t hit = (px >= x && py >= y &&
                              (int64_t)px < (int64_t)x + (int64_t)w &&
                              (int64_t)py < (int64_t)y + (int64_t)h) ? 1u : 0u;
        ok = d->message_iter_append_basic(&it, SB_DBUS_TYPE_BOOLEAN, &hit) != 0;
    } else if (strcmp(member, "GrabFocus") == 0) {
        sb_dbus_bool_t grabbed = 0u;
        if (n && !(n->flags & UI_A11Y_FLAG_DISABLED) && c->host != 0uLL) {
            int32_t lo = (int32_t)(uint32_t)(n->id & 0xFFFFFFFFu);
            int32_t hi = (int32_t)(uint32_t)(n->id >> 32);
            grabbed = blood_ui_post_event(c->host, UI_EV_A11Y_ACTION, UI_A11Y_ACT_FOCUS, lo, hi) != 0uLL ? 1u : 0u;
        }
        ok = d->message_iter_append_basic(&it, SB_DBUS_TYPE_BOOLEAN, &grabbed) != 0;
    } else {
        d->message_unref(rep);
        sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_METHOD, "Unknown Component method");
        return;
    }
    if (ok) sb_dbus_send_and_unref(d, c->conn, rep);
    else d->message_unref(rep);
}

static inline void sb_a11y_handle_text(const SbA11yCtx *c, const SbA11yNode *n,
                                       SbDBusMessage *msg, const char *member) {
    const SbDBusApi *d = c->d;
    size_t tl = 0;
    const char *tx = sb_a11y_node_text(n, &tl);
    SbDBusMessageIter args;
    if (strcmp(member, "GetText") == 0) {
        int32_t s0 = 0, s1 = -1;
        if (!d->message_iter_init(msg, &args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_INT32) {
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected (ii)");
            return;
        }
        d->message_iter_get_basic(&args, &s0);
        if (!d->message_iter_next(&args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_INT32) {
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected (ii)");
            return;
        }
        d->message_iter_get_basic(&args, &s1);
        char *sub = sb_a11y_utf8_slice_cp(tx, tl, s0, s1);
        SbDBusMessage *rep = d->message_new_method_return(msg);
        if (rep) {
            SbDBusMessageIter it;
            d->message_iter_init_append(rep, &it);
            if (sb_dbus_append_str(d, &it, sub ? sub : "")) sb_dbus_send_and_unref(d, c->conn, rep);
            else d->message_unref(rep);
        }
        free(sub);
        return;
    }
    if (strcmp(member, "GetStringAtOffset") == 0) {
        int32_t off = 0;
        uint32_t gran = SB_ATSPI_GRAN_CHAR;
        if (!d->message_iter_init(msg, &args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_INT32) {
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected (iu)");
            return;
        }
        d->message_iter_get_basic(&args, &off);
        if (!d->message_iter_next(&args) || d->message_iter_get_arg_type(&args) != SB_DBUS_TYPE_UINT32) {
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_INVALID_ARGS, "Expected (iu)");
            return;
        }
        d->message_iter_get_basic(&args, &gran);
        int32_t s0 = 0, s1 = 0;
        char *sub = sb_a11y_utf8_at_offset(tx, tl, off, gran, &s0, &s1);
        SbDBusMessage *rep = d->message_new_method_return(msg);
        if (rep) {
            SbDBusMessageIter it;
            d->message_iter_init_append(rep, &it);
            if (sb_dbus_append_str(d, &it, sub ? sub : "") &&
                d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &s0) &&
                d->message_iter_append_basic(&it, SB_DBUS_TYPE_INT32, &s1)) {
                sb_dbus_send_and_unref(d, c->conn, rep);
            } else {
                d->message_unref(rep);
            }
        }
        free(sub);
        return;
    }
    sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_METHOD, "Unknown Text method");
}

static inline void sb_a11y_handle_introspect(const SbA11yCtx *c, const SbA11yNode *n,
                                             SbDBusMessage *msg) {
    const SbDBusApi *d = c->d;
    char xml[2048];
    const char *extra = !n
        ? "<interface name=\"org.a11y.atspi.Application\">"
          "<property name=\"ToolkitName\" type=\"s\" access=\"read\"/>"
          "<property name=\"Version\" type=\"s\" access=\"read\"/>"
          "<property name=\"AtspiVersion\" type=\"s\" access=\"read\"/>"
          "<property name=\"Id\" type=\"i\" access=\"readwrite\"/>"
          "</interface>"
        : (sb_a11y_node_has_text(n)
              ? "<interface name=\"org.a11y.atspi.Text\">"
                "<property name=\"CharacterCount\" type=\"i\" access=\"read\"/>"
                "<property name=\"CaretOffset\" type=\"i\" access=\"read\"/>"
                "<method name=\"GetText\"><arg direction=\"in\" type=\"i\"/><arg direction=\"in\" type=\"i\"/><arg direction=\"out\" type=\"s\"/></method>"
                "<method name=\"GetStringAtOffset\"><arg direction=\"in\" type=\"i\"/><arg direction=\"in\" type=\"u\"/><arg direction=\"out\" type=\"s\"/><arg direction=\"out\" type=\"i\"/><arg direction=\"out\" type=\"i\"/></method>"
                "</interface>"
              : "");
    snprintf(xml, sizeof(xml),
             "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\" "
             "\"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n"
             "<node>"
             "<interface name=\"org.a11y.atspi.Accessible\">"
             "<property name=\"Name\" type=\"s\" access=\"read\"/>"
             "<property name=\"Description\" type=\"s\" access=\"read\"/>"
             "<property name=\"Parent\" type=\"(so)\" access=\"read\"/>"
             "<property name=\"ChildCount\" type=\"i\" access=\"read\"/>"
             "<method name=\"GetRole\"><arg direction=\"out\" type=\"u\"/></method>"
             "<method name=\"GetState\"><arg direction=\"out\" type=\"au\"/></method>"
             "<method name=\"GetChildren\"><arg direction=\"out\" type=\"a(so)\"/></method>"
             "</interface>"
             "<interface name=\"org.a11y.atspi.Component\"/>"
             "%s"
             "<interface name=\"org.freedesktop.DBus.Properties\"/>"
             "<interface name=\"org.freedesktop.DBus.Introspectable\"/>"
             "</node>",
             extra);
    SbDBusMessage *rep = d->message_new_method_return(msg);
    if (!rep) return;
    SbDBusMessageIter it;
    d->message_iter_init_append(rep, &it);
    if (sb_dbus_append_str(d, &it, xml)) sb_dbus_send_and_unref(d, c->conn, rep);
    else d->message_unref(rep);
}

static inline void sb_a11y_dispatch_call(const SbA11yCtx *c, SbDBusMessage *msg) {
    const SbDBusApi *d = c->d;
    const char *path = d->message_get_path(msg);
    const char *iface = d->message_get_interface(msg);
    const char *member = d->message_get_member(msg);
    if (!path || !member) return;
    if (!iface) iface = "";

    if (strcmp(iface, SB_IFACE_PEER) == 0 && strcmp(member, "Ping") == 0) {
        sb_dbus_send_and_unref(d, c->conn, d->message_new_method_return(msg));
        return;
    }
    if (strcmp(path, SB_A11Y_CACHE_PATH) == 0) {
        sb_a11y_handle_cache(c, msg, iface, member);
        return;
    }

    uint32_t idx = SB_A11Y_NONE;
    if (strcmp(path, SB_A11Y_ROOT_PATH) != 0) {
        uint64_t id = 0uLL;
        if (!sb_a11y_parse_node_path(path, &id) ||
            (idx = sb_a11y_tree_find(c->tree, id)) == SB_A11Y_NONE) {
            sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_OBJECT, "Unknown accessible");
            return;
        }
    }
    const SbA11yNode *n = (idx == SB_A11Y_NONE) ? NULL : &c->tree->nodes[idx];

    if (strcmp(iface, SB_IFACE_PROPS) == 0) {
        sb_a11y_handle_props(c, idx, msg, member);
    } else if (strcmp(iface, SB_IFACE_ACCESSIBLE) == 0) {
        sb_a11y_handle_accessible(c, idx, msg, member);
    } else if (strcmp(iface, SB_IFACE_COMPONENT) == 0) {
        sb_a11y_handle_component(c, idx, msg, member);
    } else if (strcmp(iface, SB_IFACE_TEXT) == 0 && n && sb_a11y_node_has_text(n)) {
        sb_a11y_handle_text(c, n, msg, member);
    } else if (strcmp(iface, SB_IFACE_APPLICATION) == 0 && !n &&
               (strcmp(member, "GetLocale") == 0 || strcmp(member, "GetApplicationBusAddress") == 0)) {
        SbDBusMessage *rep = d->message_new_method_return(msg);
        if (rep) {
            SbDBusMessageIter it;
            d->message_iter_init_append(rep, &it);
            if (sb_dbus_append_str(d, &it, "")) sb_dbus_send_and_unref(d, c->conn, rep);
            else d->message_unref(rep);
        }
    } else if (strcmp(iface, SB_IFACE_INTROSPECT) == 0 && strcmp(member, "Introspect") == 0) {
        sb_a11y_handle_introspect(c, n, msg);
    } else {
        sb_dbus_send_error(d, c->conn, msg, SB_DBUS_ERR_UNKNOWN_IFACE, "Unknown interface");
    }
}
