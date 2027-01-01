// Optional Wayland org.freedesktop.portal.GlobalShortcuts backend via
// dlopen("libdbus-1.so.3", RTLD_LAZY | RTLD_LOCAL). Zero build-time or DT_NEEDED
// dependency on libdbus-1; runs all portal session/bind/signal I/O on a lazy
// background thread so the UI thread never blocks on compositor dialogs.
#pragma once

#include "shell_linux_hotkeys.h"
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <time.h>
#include <unistd.h>

#define SB_DBUS_BUS_SESSION      0
#define SB_DBUS_TYPE_INVALID     0
#define SB_DBUS_TYPE_UINT32      ((int)'u')
#define SB_DBUS_TYPE_STRING      ((int)'s')
#define SB_DBUS_TYPE_OBJECT_PATH ((int)'o')
#define SB_DBUS_TYPE_ARRAY       ((int)'a')
#define SB_DBUS_TYPE_VARIANT     ((int)'v')
#define SB_DBUS_TYPE_STRUCT      ((int)'r')
#define SB_DBUS_TYPE_DICT_ENTRY  ((int)'e')

#define SB_PORTAL_BUS_NAME   "org.freedesktop.portal.Desktop"
#define SB_PORTAL_OBJ_PATH   "/org/freedesktop/portal/desktop"
#define SB_PORTAL_GS_IFACE   "org.freedesktop.portal.GlobalShortcuts"
#define SB_PORTAL_REQ_IFACE  "org.freedesktop.portal.Request"
#define SB_PORTAL_SES_IFACE  "org.freedesktop.portal.Session"
#define SB_DBUS_IFACE        "org.freedesktop.DBus"
#define SB_DBUS_OBJ_PATH     "/org/freedesktop/DBus"
#define SB_DBUS_PROPS_IFACE  "org.freedesktop.DBus.Properties"

#define SB_HK_PORTAL_PROBE_TIMEOUT_MS 250
#define SB_HK_PORTAL_WAIT_MS          1500
#define SB_HK_PORTAL_DEBOUNCE_NS      25000000uLL
#define SB_HK_PORTAL_CREATE_TTL_NS    5000000000uLL

// ABI-frozen libdbus-1.0 structs (verified against <dbus/dbus.h> in tests/hotkeys_linux_test.c).
typedef struct {
    const char  *name;
    const char  *message;
    unsigned int dummy1 : 1;
    unsigned int dummy2 : 1;
    unsigned int dummy3 : 1;
    unsigned int dummy4 : 1;
    unsigned int dummy5 : 1;
    void        *padding1;
} SbDBusError;

typedef struct {
    void    *dummy1;
    void    *dummy2;
    uint32_t dummy3;
    int      dummy4, dummy5, dummy6, dummy7, dummy8, dummy9, dummy10, dummy11;
    int      pad1;
    void    *pad2;
    void    *pad3;
} SbDBusMessageIter;

typedef struct SbDBusConn SbDBusConn;
typedef struct SbDBusMsg  SbDBusMsg;
typedef uint32_t          SbDBusBool;

typedef struct {
    bool        ready;
    SbDBusBool  (*threads_init_default)(void);
    void        (*error_init)(SbDBusError *err);
    void        (*error_free)(SbDBusError *err);
    SbDBusBool  (*error_is_set)(const SbDBusError *err);
    SbDBusConn *(*bus_get_private)(int type, SbDBusError *err);
    void        (*bus_add_match)(SbDBusConn *c, const char *rule, SbDBusError *err);
    void        (*conn_set_exit_on_disconnect)(SbDBusConn *c, SbDBusBool exit_on_disc);
    void        (*conn_close)(SbDBusConn *c);
    void        (*conn_unref)(SbDBusConn *c);
    SbDBusBool  (*conn_get_unix_fd)(SbDBusConn *c, int *fd);
    void        (*conn_flush)(SbDBusConn *c);
    SbDBusBool  (*conn_read_write)(SbDBusConn *c, int timeout_ms);
    SbDBusMsg  *(*conn_pop_message)(SbDBusConn *c);
    SbDBusBool  (*conn_send)(SbDBusConn *c, SbDBusMsg *m, uint32_t *serial);
    SbDBusMsg  *(*conn_send_with_reply_and_block)(SbDBusConn *c, SbDBusMsg *m, int timeout_ms, SbDBusError *err);
    SbDBusMsg  *(*msg_new_method_call)(const char *bus, const char *path, const char *iface, const char *method);
    void        (*msg_unref)(SbDBusMsg *m);
    void        (*msg_set_no_reply)(SbDBusMsg *m, SbDBusBool no_reply);
    SbDBusBool  (*msg_is_signal)(SbDBusMsg *m, const char *iface, const char *name);
    const char *(*msg_get_path)(SbDBusMsg *m);
    SbDBusBool  (*iter_init)(SbDBusMsg *m, SbDBusMessageIter *it);
    void        (*iter_init_append)(SbDBusMsg *m, SbDBusMessageIter *it);
    SbDBusBool  (*iter_next)(SbDBusMessageIter *it);
    int         (*iter_get_arg_type)(SbDBusMessageIter *it);
    void        (*iter_get_basic)(SbDBusMessageIter *it, void *val);
    void        (*iter_recurse)(SbDBusMessageIter *it, SbDBusMessageIter *sub);
    SbDBusBool  (*iter_append_basic)(SbDBusMessageIter *it, int type, const void *val);
    SbDBusBool  (*iter_open_container)(SbDBusMessageIter *it, int type, const char *sig, SbDBusMessageIter *sub);
    SbDBusBool  (*iter_close_container)(SbDBusMessageIter *it, SbDBusMessageIter *sub);
} SbDBusApi;

typedef struct {
    uint32_t id;
    char     trigger[96];
} SbHkPortalEntry;

typedef struct {
    uint32_t id;
    char     trigger[256];
} SbHkPortalAssigned;

typedef void (*SbHkPortalFireFn)(void *ctx, uint32_t id);
typedef void (*SbHkPortalStatusFn)(void *ctx, uint32_t id, bool bound);

typedef struct SbHkPortal {
    SbDBusApi        api;
    pthread_t        thread;
    bool             started;
    pthread_mutex_t  mu;
    pthread_cond_t   probe_cv;
    int              wake_r;
    int              wake_w;
    bool             stop;
    bool             probed;
    bool             available;
    bool             recording;
    uint64_t         gen;
    uint64_t         dirty_at_ns;
    uint32_t         n_desired;
    SbHkPortalEntry    desired[SB_HK_MAX_SLOTS];
    uint32_t           n_assigned;
    SbHkPortalAssigned assigned[SB_HK_MAX_SLOTS];
    char               summon_trigger[256];
    SbHkPortalFireFn   on_fire;
    void              *on_fire_ctx;
    SbHkPortalStatusFn on_status;
    void              *on_status_ctx;
} SbHkPortal;

static inline uint64_t sb_hk_portal_mono_ns(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (uint64_t)ts.tv_sec * 1000000000uLL + (uint64_t)ts.tv_nsec;
}

static inline bool sb_hk_dbus_sym(void *dl, const char *name, void *dst, size_t sz) {
    void *p = dlsym(dl, name);
    if (!p) return false;
    memcpy(dst, &p, sz);
    return true;
}

// Handle is intentionally never dlclose'd because libdbus registers process-global thread state.
static inline bool sb_hk_dbus_load(SbDBusApi *a, const char *soname) {
    if (!a || !soname || !soname[0]) return false;
    memset(a, 0, sizeof(*a));
    void *dl = dlopen(soname, RTLD_LAZY | RTLD_LOCAL);
    if (!dl) return false;
#define SB_LOAD(field, sym) if (!sb_hk_dbus_sym(dl, sym, &a->field, sizeof(a->field))) return false
    SB_LOAD(threads_init_default,           "dbus_threads_init_default");
    SB_LOAD(error_init,                     "dbus_error_init");
    SB_LOAD(error_free,                     "dbus_error_free");
    SB_LOAD(error_is_set,                   "dbus_error_is_set");
    SB_LOAD(bus_get_private,                "dbus_bus_get_private");
    SB_LOAD(bus_add_match,                  "dbus_bus_add_match");
    SB_LOAD(conn_set_exit_on_disconnect,    "dbus_connection_set_exit_on_disconnect");
    SB_LOAD(conn_close,                     "dbus_connection_close");
    SB_LOAD(conn_unref,                     "dbus_connection_unref");
    SB_LOAD(conn_get_unix_fd,               "dbus_connection_get_unix_fd");
    SB_LOAD(conn_flush,                     "dbus_connection_flush");
    SB_LOAD(conn_read_write,                "dbus_connection_read_write");
    SB_LOAD(conn_pop_message,               "dbus_connection_pop_message");
    SB_LOAD(conn_send,                      "dbus_connection_send");
    SB_LOAD(conn_send_with_reply_and_block, "dbus_connection_send_with_reply_and_block");
    SB_LOAD(msg_new_method_call,            "dbus_message_new_method_call");
    SB_LOAD(msg_unref,                      "dbus_message_unref");
    SB_LOAD(msg_set_no_reply,               "dbus_message_set_no_reply");
    SB_LOAD(msg_is_signal,                  "dbus_message_is_signal");
    SB_LOAD(msg_get_path,                   "dbus_message_get_path");
    SB_LOAD(iter_init,                      "dbus_message_iter_init");
    SB_LOAD(iter_init_append,               "dbus_message_iter_init_append");
    SB_LOAD(iter_next,                      "dbus_message_iter_next");
    SB_LOAD(iter_get_arg_type,              "dbus_message_iter_get_arg_type");
    SB_LOAD(iter_get_basic,                 "dbus_message_iter_get_basic");
    SB_LOAD(iter_recurse,                   "dbus_message_iter_recurse");
    SB_LOAD(iter_append_basic,              "dbus_message_iter_append_basic");
    SB_LOAD(iter_open_container,            "dbus_message_iter_open_container");
    SB_LOAD(iter_close_container,           "dbus_message_iter_close_container");
#undef SB_LOAD
    (void)a->threads_init_default();
    a->ready = true;
    return true;
}

static inline bool sb_hk_portal_has_bus_env(void) {
    const char *addr = getenv("DBUS_SESSION_BUS_ADDRESS");
    if (addr && addr[0]) return true;
    const char *rt = getenv("XDG_RUNTIME_DIR");
    if (!rt || !rt[0]) return false;
    char path[512];
    int n = snprintf(path, sizeof(path), "%s/bus", rt);
    return n > 0 && (size_t)n < sizeof(path) && access(path, F_OK) == 0;
}

static inline bool sb_hk_dbus_dict_put_str(const SbDBusApi *a, SbDBusMessageIter *dict,
                                           const char *key, const char *val) {
    SbDBusMessageIter entry, var;
    if (!a->iter_open_container(dict, SB_DBUS_TYPE_DICT_ENTRY, NULL, &entry)) return false;
    bool ok = a->iter_append_basic(&entry, SB_DBUS_TYPE_STRING, &key) &&
              a->iter_open_container(&entry, SB_DBUS_TYPE_VARIANT, "s", &var);
    if (ok) {
        ok = a->iter_append_basic(&var, SB_DBUS_TYPE_STRING, &val) != 0u;
        if (!a->iter_close_container(&entry, &var)) ok = false;
    }
    if (!a->iter_close_container(dict, &entry)) ok = false;
    return ok;
}

#include "shell_linux_hotkeys_portal_app.h"

static inline bool sb_hk_portal_probe_version(const SbDBusApi *a, SbDBusConn *conn) {
    SbDBusMsg *req = a->msg_new_method_call(
        SB_PORTAL_BUS_NAME, SB_PORTAL_OBJ_PATH, SB_DBUS_PROPS_IFACE, "Get");
    if (!req) return false;
    const char *iface = SB_PORTAL_GS_IFACE;
    const char *prop = "version";
    SbDBusMessageIter it;
    a->iter_init_append(req, &it);
    if (!a->iter_append_basic(&it, SB_DBUS_TYPE_STRING, &iface) ||
        !a->iter_append_basic(&it, SB_DBUS_TYPE_STRING, &prop)) {
        a->msg_unref(req);
        return false;
    }
    SbDBusError err;
    a->error_init(&err);
    SbDBusMsg *rep = a->conn_send_with_reply_and_block(conn, req, SB_HK_PORTAL_PROBE_TIMEOUT_MS, &err);
    a->msg_unref(req);
    if (!rep || a->error_is_set(&err)) {
        if (rep) a->msg_unref(rep);
        a->error_free(&err);
        return false;
    }
    bool ok = false;
    SbDBusMessageIter rit, vit;
    if (a->iter_init(rep, &rit) && a->iter_get_arg_type(&rit) == SB_DBUS_TYPE_VARIANT) {
        a->iter_recurse(&rit, &vit);
        if (a->iter_get_arg_type(&vit) == SB_DBUS_TYPE_UINT32) {
            uint32_t ver = 0u;
            a->iter_get_basic(&vit, &ver);
            ok = ver >= 1u;
        }
    }
    a->msg_unref(rep);
    a->error_free(&err);
    return ok;
}

static inline void sb_hk_portal_close_session(const SbDBusApi *a, SbDBusConn *conn,
                                              char *session_path, bool *session_bound) {
    if (session_path[0]) {
        SbDBusMsg *m = a->msg_new_method_call(
            SB_PORTAL_BUS_NAME, session_path, SB_PORTAL_SES_IFACE, "Close");
        if (m) {
            a->msg_set_no_reply(m, 1u);
            (void)a->conn_send(conn, m, NULL);
            a->msg_unref(m);
            a->conn_flush(conn);
        }
        session_path[0] = '\0';
    }
    *session_bound = false;
}

static inline bool sb_hk_portal_parse_shortcut_id(const char *sid, uint32_t *out_id);
#include "shell_linux_hotkeys_portal_resp.h"

static inline bool sb_hk_portal_create_session(const SbDBusApi *a, SbDBusConn *conn,
                                               uint32_t seq, char *req_path_out, size_t req_cap) {
    req_path_out[0] = '\0';
    SbDBusMsg *m = a->msg_new_method_call(
        SB_PORTAL_BUS_NAME, SB_PORTAL_OBJ_PATH, SB_PORTAL_GS_IFACE, "CreateSession");
    if (!m) return false;
    char htok[64], stok[64];
    snprintf(htok, sizeof(htok), "sb_req_%d_%u", (int)getpid(), seq);
    snprintf(stok, sizeof(stok), "sb_ses_%d_%u", (int)getpid(), seq);
    SbDBusMessageIter it, dict;
    a->iter_init_append(m, &it);
    bool ok = a->iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "{sv}", &dict) &&
              sb_hk_dbus_dict_put_str(a, &dict, "handle_token", htok) &&
              sb_hk_dbus_dict_put_str(a, &dict, "session_handle_token", stok) &&
              a->iter_close_container(&it, &dict);
    if (!ok) { a->msg_unref(m); return false; }

    SbDBusError err;
    a->error_init(&err);
    SbDBusMsg *rep = a->conn_send_with_reply_and_block(conn, m, 1000, &err);
    a->msg_unref(m);
    if (!rep || a->error_is_set(&err)) {
        fprintf(stderr, "switchblade: the desktop portal refused the shortcut: %s\n",
                a->error_is_set(&err) && err.message ? err.message : "no reply");
        if (rep) a->msg_unref(rep);
        a->error_free(&err);
        return false;
    }
    ok = sb_hk_dbus_read_obj_path(a, rep, req_path_out, req_cap);
    a->msg_unref(rep);
    a->error_free(&err);
    return ok;
}

static inline bool sb_hk_portal_bind_shortcuts(const SbDBusApi *a, SbDBusConn *conn,
                                               const char *session_path, uint32_t seq,
                                               const SbHkPortalEntry *entries, uint32_t count,
                                               char *req_path_out, size_t req_cap) {
    req_path_out[0] = '\0';
    SbDBusMsg *m = a->msg_new_method_call(
        SB_PORTAL_BUS_NAME, SB_PORTAL_OBJ_PATH, SB_PORTAL_GS_IFACE, "BindShortcuts");
    if (!m) return false;
    SbDBusMessageIter it, arr, opts;
    a->iter_init_append(m, &it);
    bool ok = a->iter_append_basic(&it, SB_DBUS_TYPE_OBJECT_PATH, &session_path) &&
              a->iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "(sa{sv})", &arr);
    for (uint32_t i = 0u; ok && i < count; i++) {
        char sid[32], desc[160];
        snprintf(sid, sizeof(sid), "sb-%u", entries[i].id);
        if (entries[i].id == 1u) {
            snprintf(desc, sizeof(desc), "Toggle Compass");
        } else {
            snprintf(desc, sizeof(desc), "Compass shortcut (%s)", entries[i].trigger);
        }
        const char *sid_p = sid;
        SbDBusMessageIter st, sdict;
        ok = a->iter_open_container(&arr, SB_DBUS_TYPE_STRUCT, NULL, &st) &&
             a->iter_append_basic(&st, SB_DBUS_TYPE_STRING, &sid_p) &&
             a->iter_open_container(&st, SB_DBUS_TYPE_ARRAY, "{sv}", &sdict) &&
             sb_hk_dbus_dict_put_str(a, &sdict, "description", desc) &&
             sb_hk_dbus_dict_put_str(a, &sdict, "preferred_trigger", entries[i].trigger) &&
             a->iter_close_container(&st, &sdict) &&
             a->iter_close_container(&arr, &st);
    }
    if (ok) ok = a->iter_close_container(&it, &arr) != 0u;
    const char *parent = "";
    char htok[64];
    snprintf(htok, sizeof(htok), "sb_bind_%d_%u", (int)getpid(), seq);
    if (ok) {
        ok = a->iter_append_basic(&it, SB_DBUS_TYPE_STRING, &parent) &&
             a->iter_open_container(&it, SB_DBUS_TYPE_ARRAY, "{sv}", &opts) &&
             sb_hk_dbus_dict_put_str(a, &opts, "handle_token", htok) &&
             a->iter_close_container(&it, &opts);
    }
    if (!ok) { a->msg_unref(m); return false; }

    SbDBusError err;
    a->error_init(&err);
    SbDBusMsg *rep = a->conn_send_with_reply_and_block(conn, m, 2000, &err);
    a->msg_unref(m);
    ok = (rep != NULL && !a->error_is_set(&err) && sb_hk_dbus_read_obj_path(a, rep, req_path_out, req_cap));
    if (rep) a->msg_unref(rep);
    a->error_free(&err);
    return ok;
}

static inline bool sb_hk_portal_parse_shortcut_id(const char *sid, uint32_t *out_id) {
    if (!sid || strncmp(sid, "sb-", 3) != 0 || sid[3] < '0' || sid[3] > '9') return false;
    const char *end = NULL;
    uint64_t v = gui2_parse_u64(sid + 3, &end);
    if (!end || *end != '\0' || v == 0u || v > UINT32_MAX) return false;
    *out_id = (uint32_t)v;
    return true;
}

static inline void sb_hk_portal_handle_msg(SbHkPortal *p, SbDBusMsg *msg,
                                           SbHkPortalPending *pend,
                                           char *session_path, size_t ses_cap,
                                           bool *session_bound, SbHkPortalEvents *ev) {
    const SbDBusApi *a = &p->api;
    if (sb_hk_portal_handle_lifecycle(a, msg, pend, session_path, session_bound, ev)) return;
    if (sb_hk_portal_handle_shortcuts_changed(p, msg, pend, session_path, *session_bound)) return;
    if (pend->bind_req[0] && a->msg_is_signal(msg, SB_PORTAL_REQ_IFACE, "Response")) {
        const char *path = a->msg_get_path(msg);
        if (path && strcmp(path, pend->bind_req) == 0) {
            pend->bind_req[0] = '\0';
            sb_hk_portal_handle_bind_resp(p, msg, pend, ev);
            return;
        }
    }
    if (pend->create_req[0] && a->msg_is_signal(msg, SB_PORTAL_REQ_IFACE, "Response")) {
        const char *path = a->msg_get_path(msg);
        if (!path || strcmp(path, pend->create_req) != 0) return;
        pend->create_req[0] = '\0';
        pend->create_deadline = 0u;
        SbDBusMessageIter it, dict, entry, var;
        if (!a->iter_init(msg, &it) || a->iter_get_arg_type(&it) != SB_DBUS_TYPE_UINT32) {
            ev->create_failed = true;
            return;
        }
        uint32_t code = 1u;
        a->iter_get_basic(&it, &code);
        if (code != 0u || !a->iter_next(&it) || a->iter_get_arg_type(&it) != SB_DBUS_TYPE_ARRAY) {
            ev->create_failed = true;
            return;
        }
        a->iter_recurse(&it, &dict);
        while (a->iter_get_arg_type(&dict) == SB_DBUS_TYPE_DICT_ENTRY) {
            a->iter_recurse(&dict, &entry);
            const char *k = NULL;
            if (a->iter_get_arg_type(&entry) == SB_DBUS_TYPE_STRING) {
                a->iter_get_basic(&entry, &k);
                if (k && strcmp(k, "session_handle") == 0 &&
                    a->iter_next(&entry) && a->iter_get_arg_type(&entry) == SB_DBUS_TYPE_VARIANT) {
                    a->iter_recurse(&entry, &var);
                    int vt = a->iter_get_arg_type(&var);
                    if (vt == SB_DBUS_TYPE_STRING || vt == SB_DBUS_TYPE_OBJECT_PATH) {
                        const char *sh = NULL;
                        a->iter_get_basic(&var, &sh);
                        if (sh && sh[0] && strlen(sh) < ses_cap) {
                            snprintf(session_path, ses_cap, "%s", sh);
                        }
                    }
                }
            }
            a->iter_next(&dict);
        }
        if (!session_path[0]) ev->create_failed = true;
        return;
    }

    if (session_path[0] && a->msg_is_signal(msg, SB_PORTAL_GS_IFACE, "Activated")) {
        SbDBusMessageIter it;
        if (!a->iter_init(msg, &it) || a->iter_get_arg_type(&it) != SB_DBUS_TYPE_OBJECT_PATH) return;
        const char *sh = NULL;
        a->iter_get_basic(&it, &sh);
        if (!sh || strcmp(sh, session_path) != 0) return;
        if (!a->iter_next(&it) || a->iter_get_arg_type(&it) != SB_DBUS_TYPE_STRING) return;
        const char *sid = NULL;
        a->iter_get_basic(&it, &sid);
        uint32_t id = 0u;
        if (!sb_hk_portal_parse_shortcut_id(sid, &id)) return;

        bool fire = false;
        pthread_mutex_lock(&p->mu);
        if (!p->recording && !p->stop) {
            for (uint32_t i = 0u; i < p->n_desired; i++) {
                if (p->desired[i].id == id) { fire = true; break; }
            }
        }
        pthread_mutex_unlock(&p->mu);
        if (fire && p->on_fire) p->on_fire(p->on_fire_ctx, id);
    }
}

static inline void sb_hk_portal_drain(SbHkPortal *p, SbDBusConn *conn,
                                      SbHkPortalPending *pend, char *session_path, size_t ses_cap,
                                      bool *session_bound, SbHkPortalEvents *ev) {
    SbDBusMsg *msg = NULL;
    while ((msg = p->api.conn_pop_message(conn)) != NULL) {
        sb_hk_portal_handle_msg(p, msg, pend, session_path, ses_cap, session_bound, ev);
        p->api.msg_unref(msg);
    }
}

static inline void *sb_hk_portal_thread(void *arg) {
    SbHkPortal *p = (SbHkPortal *)arg;
    const SbDBusApi *a = &p->api;
    SbDBusError err;
    a->error_init(&err);
    SbDBusConn *conn = a->bus_get_private(SB_DBUS_BUS_SESSION, &err);
    if (!conn || a->error_is_set(&err)) {
        if (conn) { a->conn_close(conn); a->conn_unref(conn); }
        a->error_free(&err);
        pthread_mutex_lock(&p->mu);
        p->available = false;
        p->probed = true;
        pthread_cond_broadcast(&p->probe_cv);
        pthread_mutex_unlock(&p->mu);
        return NULL;
    }
    a->conn_set_exit_on_disconnect(conn, 0u);
    sb_hk_portal_register_app(a, conn);
    bool avail = sb_hk_portal_probe_version(a, conn);
    int dbus_fd = -1;
    if (avail && (!a->conn_get_unix_fd(conn, &dbus_fd) || dbus_fd < 0)) avail = false;
    if (avail) sb_hk_portal_add_matches(a, conn);

    pthread_mutex_lock(&p->mu);
    p->available = avail;
    p->probed = true;
    pthread_cond_broadcast(&p->probe_cv);
    pthread_mutex_unlock(&p->mu);

    if (!avail) {
        a->conn_close(conn);
        a->conn_unref(conn);
        return NULL;
    }

    char session_path[256] = { 0 };
    SbHkPortalPending pend = { 0 };
    bool session_bound = false;
    bool portal_owned = true;
    uint64_t bound_gen = 0u;
    uint64_t rebind_at_ns = 0u;
    uint32_t seq = 1u;

    for (;;) {
        SbHkPortalEvents ev = { 0 };
        sb_hk_portal_drain(p, conn, &pend, session_path, sizeof(session_path), &session_bound, &ev);
        if (ev.bind_failed) sb_hk_portal_close_session(a, conn, session_path, &session_bound);
        if (ev.owner_changed) {
            portal_owned = ev.has_owner;
            if (portal_owned) {
                sb_hk_portal_register_app(a, conn); // A restarted portal has forgotten the id.
                bound_gen = 0u;
                rebind_at_ns = sb_hk_portal_mono_ns() + SB_HK_PORTAL_DEBOUNCE_NS;
            }
        }

        SbHkPortalEntry snap[SB_HK_MAX_SLOTS];
        uint32_t snap_n = 0u;
        uint64_t snap_gen = 0u;
        uint64_t dirty_at = 0u;
        bool stop = false, lost_summon = false;
        pthread_mutex_lock(&p->mu);
        stop = p->stop;
        snap_gen = p->gen;
        dirty_at = p->dirty_at_ns;
        if (ev.lost_active) lost_summon = sb_hk_portal_has_summon(p->desired, p->n_desired);
        if (snap_gen != bound_gen) {
            snap_n = p->n_desired;
            if (snap_n > 0u) memcpy(snap, p->desired, snap_n * sizeof(snap[0]));
        }
        pthread_mutex_unlock(&p->mu);
        if (stop) break;
        if (lost_summon) sb_hk_portal_emit_status(p, snap_gen, 1u, false);
        if (ev.lost_active) sb_hk_portal_clear_custom_assigned(p, snap_gen);

        uint64_t now = sb_hk_portal_mono_ns();
        if (pend.create_req[0] && pend.create_deadline > 0u && now >= pend.create_deadline) {
            pend.create_req[0] = '\0';
            pend.create_deadline = 0u;
            ev.create_failed = true;
        }
        if (ev.create_failed && pend.create_gen == snap_gen) {
            bound_gen = snap_gen;
            if (pend.create_has_summon) sb_hk_portal_emit_status(p, snap_gen, 1u, false);
            sb_hk_portal_clear_custom_assigned(p, snap_gen);
        }

        int timeout_ms = -1;
        if (snap_gen != bound_gen && !pend.create_req[0]) {
            uint64_t ready_at = dirty_at + SB_HK_PORTAL_DEBOUNCE_NS;
            if (rebind_at_ns > ready_at) ready_at = rebind_at_ns;
            if (!portal_owned) {
                if (!lost_summon && sb_hk_portal_has_summon(snap, snap_n)) {
                    sb_hk_portal_emit_status(p, snap_gen, 1u, false);
                }
                sb_hk_portal_clear_custom_assigned(p, snap_gen);
                bound_gen = snap_gen;
            } else if (now < ready_at) {
                timeout_ms = (int)((ready_at - now + 999999uLL) / 1000000uLL);
            } else if (snap_n == 0u) {
                pend.bind_req[0] = '\0';
                sb_hk_portal_close_session(a, conn, session_path, &session_bound);
                bound_gen = snap_gen;
            } else {
                bool has_summon = sb_hk_portal_has_summon(snap, snap_n);
                // Several portal backends allow BindShortcuts once per session; recreate on rebind.
                if (session_bound) {
                    pend.bind_req[0] = '\0';
                    sb_hk_portal_close_session(a, conn, session_path, &session_bound);
                }
                if (!session_path[0]) {
                    if (sb_hk_portal_create_session(a, conn, seq++, pend.create_req, sizeof(pend.create_req))) {
                        pend.create_deadline = sb_hk_portal_mono_ns() + SB_HK_PORTAL_CREATE_TTL_NS;
                        pend.create_gen = snap_gen;
                        pend.create_has_summon = has_summon;
                        continue; // Drain any Response queued during the blocking call.
                    }
                    bound_gen = snap_gen;
                    if (has_summon) sb_hk_portal_emit_status(p, snap_gen, 1u, false);
                    sb_hk_portal_clear_custom_assigned(p, snap_gen);
                    continue; // Drain any NameOwnerChanged queued during the blocking call.
                } else {
                    if (sb_hk_portal_bind_shortcuts(a, conn, session_path, seq++, snap, snap_n,
                                                    pend.bind_req, sizeof(pend.bind_req))) {
                        session_bound = true;
                        pend.bind_gen = snap_gen;
                        pend.bind_has_summon = has_summon;
                    } else {
                        sb_hk_portal_close_session(a, conn, session_path, &session_bound);
                        if (has_summon) sb_hk_portal_emit_status(p, snap_gen, 1u, false);
                        sb_hk_portal_clear_custom_assigned(p, snap_gen);
                    }
                    bound_gen = snap_gen;
                    continue;
                }
            }
        }
        if (pend.create_req[0] && pend.create_deadline > 0u) {
            now = sb_hk_portal_mono_ns();
            int rem = now < pend.create_deadline ? (int)((pend.create_deadline - now + 999999uLL) / 1000000uLL) : 0;
            if (timeout_ms < 0 || rem < timeout_ms) timeout_ms = rem;
        }

        struct pollfd fds[2] = {
            { .fd = dbus_fd,   .events = POLLIN },
            { .fd = p->wake_r, .events = POLLIN },
        };
        int pr = poll(fds, 2, timeout_ms);
        if (pr < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (fds[1].revents & POLLIN) {
            uint8_t buf[64];
            while (read(p->wake_r, buf, sizeof(buf)) > 0) {}
        }
        if (fds[0].revents & (POLLERR | POLLHUP | POLLNVAL)) break;
        if (fds[0].revents & POLLIN) {
            if (!a->conn_read_write(conn, 0)) break;
        }
    }

    sb_hk_portal_close_session(a, conn, session_path, &session_bound);
    a->conn_close(conn);
    a->conn_unref(conn);
    return NULL;
}

static inline void sb_hk_portal_wake(SbHkPortal *p) {
    if (p && p->wake_w >= 0) {
        uint8_t b = 1u;
        ssize_t ignored = write(p->wake_w, &b, 1);
        (void)ignored;
    }
}

static inline void sb_hk_portal_destroy(SbHkPortal *p) {
    if (!p) return;
    if (p->started) {
        pthread_mutex_lock(&p->mu);
        p->stop = true;
        pthread_mutex_unlock(&p->mu);
        sb_hk_portal_wake(p);
        (void)pthread_join(p->thread, NULL);
        p->started = false;
    }
    if (p->wake_r >= 0) close(p->wake_r);
    if (p->wake_w >= 0) close(p->wake_w);
    pthread_cond_destroy(&p->probe_cv);
    pthread_mutex_destroy(&p->mu);
    free(p);
}

// Lazily create and probe the GlobalShortcuts portal. Returns true iff the portal is available.
static inline bool sb_hk_portal_ensure(SbHotkeyMgr *mgr, const char *soname,
                                       SbHkPortalFireFn on_fire, void *on_fire_ctx,
                                       SbHkPortalStatusFn on_status, void *on_status_ctx) {
    if (!mgr) return false;
    if (!mgr->portal) {
        if (!sb_hk_portal_has_bus_env()) return false;
        SbHkPortal *p = (SbHkPortal *)calloc(1, sizeof(*p));
        if (!p) return false;
        p->wake_r = -1;
        p->wake_w = -1;
        p->on_fire = on_fire;
        p->on_fire_ctx = on_fire_ctx;
        p->on_status = on_status;
        p->on_status_ctx = on_status_ctx;
        p->recording = mgr->recording;
        pthread_mutex_init(&p->mu, NULL);
        pthread_condattr_t ca;
        pthread_condattr_init(&ca);
        pthread_condattr_setclock(&ca, CLOCK_MONOTONIC);
        pthread_cond_init(&p->probe_cv, &ca);
        pthread_condattr_destroy(&ca);

        if (!sb_hk_dbus_load(&p->api, soname ? soname : "libdbus-1.so.3")) {
            p->probed = true;
            p->available = false;
            mgr->portal = p;
            return false;
        }
        int wfds[2] = { -1, -1 };
        if (pipe2(wfds, O_CLOEXEC | O_NONBLOCK) != 0) {
            sb_hk_portal_destroy(p);
            return false;
        }
        p->wake_r = wfds[0];
        p->wake_w = wfds[1];
        if (pthread_create(&p->thread, NULL, sb_hk_portal_thread, p) != 0) {
            sb_hk_portal_destroy(p);
            return false;
        }
        p->started = true;
        mgr->portal = p;
    }

    SbHkPortal *p = mgr->portal;
    pthread_mutex_lock(&p->mu);
    if (!p->probed) {
        struct timespec dl;
        clock_gettime(CLOCK_MONOTONIC, &dl);
        uint64_t ns = (uint64_t)dl.tv_nsec + (uint64_t)SB_HK_PORTAL_WAIT_MS * 1000000uLL;
        dl.tv_sec += (time_t)(ns / 1000000000uLL);
        dl.tv_nsec = (long)(ns % 1000000000uLL);
        while (!p->probed) {
            if (pthread_cond_timedwait(&p->probe_cv, &p->mu, &dl) == ETIMEDOUT) break;
        }
    }
    bool avail = p->probed && p->available;
    pthread_mutex_unlock(&p->mu);
    return avail;
}

static inline void sb_hk_portal_sync(SbHotkeyMgr *mgr) {
    if (!mgr || !mgr->portal) return;
    SbHkPortal *p = mgr->portal;
    pthread_mutex_lock(&p->mu);
    uint32_t n = 0u;
    for (uint32_t i = 0u; i < SB_HK_MAX_SLOTS && n < SB_HK_MAX_SLOTS; i++) {
        const SbHotkeySlot *sl = &mgr->slots[i];
        if (!sl->used) continue;
        if (sb_hk_format_xdg_trigger(sl->mac_kc, sl->mods, p->desired[n].trigger, sizeof(p->desired[n].trigger))) {
            p->desired[n].id = sl->id;
            n++;
        }
    }
    p->n_desired = n;
    if (!sb_hk_portal_has_summon(p->desired, n)) p->summon_trigger[0] = '\0';
    sb_hk_portal_prune_assigned_locked(p);
    p->gen++;
    p->dirty_at_ns = sb_hk_portal_mono_ns();
    pthread_mutex_unlock(&p->mu);
    sb_hk_portal_wake(p);
}

static inline bool sb_hk_portal_register_ex(SbHotkeyMgr *mgr, const char *soname,
                                            SbHkPortalFireFn on_fire, void *on_fire_ctx,
                                            SbHkPortalStatusFn on_status, void *on_status_ctx,
                                            uint64_t id, uint64_t mac_kc, uint64_t mods_raw) {
    if (!mgr || id == 0u || id > UINT32_MAX) return false;
    uint32_t mods = (uint32_t)(mods_raw & SB_HK_MOD_MASK);
    char trig[96];
    if (!sb_hk_format_xdg_trigger(mac_kc, mods, trig, sizeof(trig))) return false;
    if (!sb_hk_portal_ensure(mgr, soname, on_fire, on_fire_ctx, on_status, on_status_ctx)) return false;

    int slot_i = sb_hk_find_slot(mgr, (uint32_t)id);
    if (slot_i < 0) slot_i = sb_hk_free_slot(mgr);
    if (slot_i < 0) return false;
    SbHotkeySlot *sl = &mgr->slots[slot_i];
    memset(sl, 0, sizeof(*sl));
    sl->used = true;
    sl->id = (uint32_t)id;
    sl->mac_kc = (uint32_t)mac_kc;
    sl->mods = mods;
    sb_hk_portal_sync(mgr);
    return true;
}

static inline bool sb_hk_portal_register(SbHotkeyMgr *mgr, const char *soname,
                                         SbHkPortalFireFn on_fire, void *on_fire_ctx,
                                         uint64_t id, uint64_t mac_kc, uint64_t mods_raw) {
    return sb_hk_portal_register_ex(mgr, soname, on_fire, on_fire_ctx, NULL, NULL, id, mac_kc, mods_raw);
}

static inline bool sb_hk_portal_unregister(SbHotkeyMgr *mgr, uint64_t id) {
    if (!mgr || id == 0u || id > UINT32_MAX) return false;
    int slot_i = sb_hk_find_slot(mgr, (uint32_t)id);
    if (slot_i < 0) return false;
    memset(&mgr->slots[slot_i], 0, sizeof(mgr->slots[slot_i]));
    sb_hk_portal_sync(mgr);
    return true;
}

static inline void sb_hk_portal_set_recording(SbHotkeyMgr *mgr, bool recording) {
    if (!mgr) return;
    mgr->recording = recording;
    if (!mgr->portal) return;
    pthread_mutex_lock(&mgr->portal->mu);
    mgr->portal->recording = recording;
    pthread_mutex_unlock(&mgr->portal->mu);
}
