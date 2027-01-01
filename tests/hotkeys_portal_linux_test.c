// Regression tests for Wayland GlobalShortcuts portal Response handling (#865)
// and portal restart / Session.Closed recovery (#902).
//
// Build and run under a private session bus:
//   clang-23 -std=c11 -O2 -Wall -Wextra -Werror \
//     -Ilibs/gui2/linux -Ilibs/ui/mac -Ilibs/switchblade_host/mac \
//     tests/hotkeys_portal_linux_test.c \
//     $(pkg-config --cflags --libs xkbcommon xcb dbus-1) -ldl -lpthread \
//     -o .build/hotkeys_portal_linux_test && dbus-run-session -- .build/hotkeys_portal_linux_test
#define _GNU_SOURCE
#include "shell_linux_internal.h"
#include "shell_linux_hotkeys_portal.h"
#include <assert.h>
#include <dbus/dbus.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    uint32_t id;
    bool     bound;
} StatusEv;

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t  cv;
    StatusEv        evs[32];
    size_t          n_evs;
    uint32_t        fired[32];
    size_t          n_fired;
} ClientLog;

typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t  cv;
    pthread_t       th;
    int             inst_id;
    bool            stop;
    bool            ready;
    bool            allow_replace;
    bool            hold_create_resp;
    uint32_t        create_code;
    uint32_t        bind_code;
    bool            bind_empty_shortcuts;
    bool            bind_omit_trigger;
    char            bind_trigger[128];
    bool            bind_include_custom;
    char            custom_trigger[128];
    int             create_calls;
    int             bind_calls;
    int             close_calls;
    int             last_bound_count;
    char            last_session[256];
} PortalMock;

static void on_status(void *ctx, uint32_t id, bool bound) {
    ClientLog *cl = (ClientLog *)ctx;
    pthread_mutex_lock(&cl->mu);
    assert(cl->n_evs < 32u);
    cl->evs[cl->n_evs++] = (StatusEv){ .id = id, .bound = bound };
    pthread_cond_broadcast(&cl->cv);
    pthread_mutex_unlock(&cl->mu);
}

static void on_fire(void *ctx, uint32_t id) {
    ClientLog *cl = (ClientLog *)ctx;
    pthread_mutex_lock(&cl->mu);
    assert(cl->n_fired < 32u);
    cl->fired[cl->n_fired++] = id;
    pthread_cond_broadcast(&cl->cv);
    pthread_mutex_unlock(&cl->mu);
}

static struct timespec deadline_ms(int ms) {
    struct timespec dl;
    clock_gettime(CLOCK_REALTIME, &dl);
    uint64_t ns = (uint64_t)dl.tv_nsec + (uint64_t)ms * 1000000uLL;
    dl.tv_sec += (time_t)(ns / 1000000000uLL);
    dl.tv_nsec = (long)(ns % 1000000000uLL);
    return dl;
}

static void sleep_ms(int ms) {
    struct timespec ts = { .tv_sec = ms / 1000, .tv_nsec = (long)(ms % 1000) * 1000000L };
    nanosleep(&ts, NULL);
}

static void append_bind_shortcut(DBusMessageIter *arr, const char *sid, bool omit_trigger, const char *trigger) {
    DBusMessageIter st, sdict, sent, svar;
    const char *tk = "trigger_description", *tv = trigger ? trigger : "";
    dbus_message_iter_open_container(arr, DBUS_TYPE_STRUCT, NULL, &st);
    dbus_message_iter_append_basic(&st, DBUS_TYPE_STRING, &sid);
    dbus_message_iter_open_container(&st, DBUS_TYPE_ARRAY, "{sv}", &sdict);
    if (!omit_trigger) {
        dbus_message_iter_open_container(&sdict, DBUS_TYPE_DICT_ENTRY, NULL, &sent);
        dbus_message_iter_append_basic(&sent, DBUS_TYPE_STRING, &tk);
        dbus_message_iter_open_container(&sent, DBUS_TYPE_VARIANT, "s", &svar);
        dbus_message_iter_append_basic(&svar, DBUS_TYPE_STRING, &tv);
        dbus_message_iter_close_container(&sent, &svar);
        dbus_message_iter_close_container(&sdict, &sent);
    }
    dbus_message_iter_close_container(&st, &sdict);
    dbus_message_iter_close_container(arr, &st);
}

static void send_bind_response(DBusConnection *c, const char *req_p, uint32_t code, bool empty_list,
                               bool omit_trigger, const char *trigger,
                               bool include_custom, const char *custom_trigger) {
    DBusMessage *sig = dbus_message_new_signal(req_p, SB_PORTAL_REQ_IFACE, "Response");
    assert(sig != NULL);
    DBusMessageIter it, dict, ent, var, arr;
    dbus_uint32_t dc = code;
    dbus_message_iter_init_append(sig, &it);
    dbus_message_iter_append_basic(&it, DBUS_TYPE_UINT32, &dc);
    dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "{sv}", &dict);
    if (code == 0u) {
        const char *k = "shortcuts";
        dbus_message_iter_open_container(&dict, DBUS_TYPE_DICT_ENTRY, NULL, &ent);
        dbus_message_iter_append_basic(&ent, DBUS_TYPE_STRING, &k);
        dbus_message_iter_open_container(&ent, DBUS_TYPE_VARIANT, "a(sa{sv})", &var);
        dbus_message_iter_open_container(&var, DBUS_TYPE_ARRAY, "(sa{sv})", &arr);
        if (!empty_list) {
            append_bind_shortcut(&arr, "sb-1", omit_trigger, trigger);
            if (include_custom) append_bind_shortcut(&arr, "sb-100", false, custom_trigger);
        }
        dbus_message_iter_close_container(&var, &arr);
        dbus_message_iter_close_container(&ent, &var);
        dbus_message_iter_close_container(&dict, &ent);
    }
    dbus_message_iter_close_container(&it, &dict);
    dbus_connection_send(c, sig, NULL);
    dbus_message_unref(sig);
}

static void emit_activated(DBusConnection *c, const char *session, const char *sid) {
    DBusMessage *sig = dbus_message_new_signal(SB_PORTAL_OBJ_PATH, SB_PORTAL_GS_IFACE, "Activated");
    assert(sig != NULL);
    DBusMessageIter it, dict;
    dbus_uint64_t ts = 1u;
    dbus_message_iter_init_append(sig, &it);
    dbus_message_iter_append_basic(&it, DBUS_TYPE_OBJECT_PATH, &session);
    dbus_message_iter_append_basic(&it, DBUS_TYPE_STRING, &sid);
    dbus_message_iter_append_basic(&it, DBUS_TYPE_UINT64, &ts);
    dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "{sv}", &dict);
    dbus_message_iter_close_container(&it, &dict);
    dbus_connection_send(c, sig, NULL);
    dbus_connection_flush(c);
    dbus_message_unref(sig);
}

static void emit_session_closed(DBusConnection *c, const char *session) {
    DBusMessage *sig = dbus_message_new_signal(session, SB_PORTAL_SES_IFACE, "Closed");
    assert(sig != NULL);
    DBusMessageIter it, dict;
    dbus_message_iter_init_append(sig, &it);
    dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "{sv}", &dict);
    dbus_message_iter_close_container(&it, &dict);
    dbus_connection_send(c, sig, NULL);
    dbus_connection_flush(c);
    dbus_message_unref(sig);
}

static int count_bound_shortcuts(DBusMessage *m, char *ses_out, size_t ses_cap) {
    DBusMessageIter it, arr;
    if (!dbus_message_iter_init(m, &it)) return 0;
    const char *sp = NULL;
    dbus_message_iter_get_basic(&it, &sp);
    if (sp && ses_out) snprintf(ses_out, ses_cap, "%s", sp);
    if (!dbus_message_iter_next(&it)) return 0;
    dbus_message_iter_recurse(&it, &arr);
    int n = 0;
    while (dbus_message_iter_get_arg_type(&arr) == DBUS_TYPE_STRUCT) {
        n++;
        dbus_message_iter_next(&arr);
    }
    return n;
}

static void *portal_thread(void *arg) {
    PortalMock *pm = (PortalMock *)arg;
    DBusError err;
    dbus_error_init(&err);
    DBusConnection *c = dbus_bus_get_private(DBUS_BUS_SESSION, &err);
    assert(c && !dbus_error_is_set(&err));
    dbus_connection_set_exit_on_disconnect(c, FALSE);
    unsigned int flags = DBUS_NAME_FLAG_REPLACE_EXISTING |
                         (pm->allow_replace ? DBUS_NAME_FLAG_ALLOW_REPLACEMENT : 0u);
    int r = dbus_bus_request_name(c, SB_PORTAL_BUS_NAME, flags, &err);
    assert(r == DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER);

    pthread_mutex_lock(&pm->mu);
    pm->ready = true;
    pthread_cond_broadcast(&pm->cv);
    pthread_mutex_unlock(&pm->mu);

    int seq = 1;
    for (;;) {
        pthread_mutex_lock(&pm->mu);
        bool stop = pm->stop;
        pthread_mutex_unlock(&pm->mu);
        if (stop) break;

        dbus_connection_read_write(c, 20);
        DBusMessage *m = NULL;
        while ((m = dbus_connection_pop_message(c)) != NULL) {
            if (dbus_message_is_method_call(m, SB_DBUS_PROPS_IFACE, "Get")) {
                DBusMessage *rep = dbus_message_new_method_return(m);
                DBusMessageIter it, var;
                dbus_uint32_t ver = 1u;
                dbus_message_iter_init_append(rep, &it);
                dbus_message_iter_open_container(&it, DBUS_TYPE_VARIANT, "u", &var);
                dbus_message_iter_append_basic(&var, DBUS_TYPE_UINT32, &ver);
                dbus_message_iter_close_container(&it, &var);
                dbus_connection_send(c, rep, NULL);
                dbus_message_unref(rep);
            } else if (dbus_message_is_method_call(m, "org.freedesktop.host.portal.Registry", "Register")) {
                DBusMessage *rep = dbus_message_new_method_return(m);
                dbus_connection_send(c, rep, NULL);
                dbus_message_unref(rep);
            } else if (dbus_message_is_method_call(m, SB_PORTAL_GS_IFACE, "CreateSession")) {
                char req_p[128], ses_p[128];
                snprintf(req_p, sizeof(req_p), "/org/freedesktop/portal/desktop/request/p%d/%d", pm->inst_id, seq);
                snprintf(ses_p, sizeof(ses_p), "/org/freedesktop/portal/desktop/session/p%d/%d", pm->inst_id, seq++);
                const char *rp = req_p, *sp = ses_p, *key = "session_handle";
                DBusMessage *rep = dbus_message_new_method_return(m);
                dbus_message_append_args(rep, DBUS_TYPE_OBJECT_PATH, &rp, DBUS_TYPE_INVALID);
                dbus_connection_send(c, rep, NULL);
                dbus_message_unref(rep);

                pthread_mutex_lock(&pm->mu);
                dbus_uint32_t cc = pm->create_code;
                bool hold = pm->hold_create_resp;
                pm->create_calls++;
                pthread_cond_broadcast(&pm->cv);
                pthread_mutex_unlock(&pm->mu);

                if (!hold) {
                    DBusMessage *sig = dbus_message_new_signal(req_p, SB_PORTAL_REQ_IFACE, "Response");
                    DBusMessageIter it, dict, ent, var;
                    dbus_message_iter_init_append(sig, &it);
                    dbus_message_iter_append_basic(&it, DBUS_TYPE_UINT32, &cc);
                    dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "{sv}", &dict);
                    if (cc == 0u) {
                        dbus_message_iter_open_container(&dict, DBUS_TYPE_DICT_ENTRY, NULL, &ent);
                        dbus_message_iter_append_basic(&ent, DBUS_TYPE_STRING, &key);
                        dbus_message_iter_open_container(&ent, DBUS_TYPE_VARIANT, "s", &var);
                        dbus_message_iter_append_basic(&var, DBUS_TYPE_STRING, &sp);
                        dbus_message_iter_close_container(&ent, &var);
                        dbus_message_iter_close_container(&dict, &ent);
                    }
                    dbus_message_iter_close_container(&it, &dict);
                    dbus_connection_send(c, sig, NULL);
                    dbus_message_unref(sig);
                }
            } else if (dbus_message_is_method_call(m, SB_PORTAL_GS_IFACE, "BindShortcuts")) {
                char req_p[128], ses_p[256] = { 0 };
                int n_bound = count_bound_shortcuts(m, ses_p, sizeof(ses_p));
                snprintf(req_p, sizeof(req_p), "/org/freedesktop/portal/desktop/request/b%d/%d", pm->inst_id, seq++);
                const char *rp = req_p;
                DBusMessage *rep = dbus_message_new_method_return(m);
                dbus_message_append_args(rep, DBUS_TYPE_OBJECT_PATH, &rp, DBUS_TYPE_INVALID);
                dbus_connection_send(c, rep, NULL);
                dbus_message_unref(rep);

                pthread_mutex_lock(&pm->mu);
                uint32_t bc = pm->bind_code;
                bool empty = pm->bind_empty_shortcuts;
                bool omit_trig = pm->bind_omit_trigger;
                bool inc_custom = pm->bind_include_custom;
                char trig[128], ctrig[128];
                snprintf(trig, sizeof(trig), "%s", pm->bind_trigger);
                snprintf(ctrig, sizeof(ctrig), "%s", pm->custom_trigger);
                pm->bind_calls++;
                pm->last_bound_count = n_bound;
                snprintf(pm->last_session, sizeof(pm->last_session), "%s", ses_p);
                pthread_cond_broadcast(&pm->cv);
                pthread_mutex_unlock(&pm->mu);

                send_bind_response(c, req_p, bc, empty, omit_trig, trig, inc_custom, ctrig);
            } else if (dbus_message_is_method_call(m, SB_PORTAL_SES_IFACE, "Close")) {
                pthread_mutex_lock(&pm->mu);
                pm->close_calls++;
                pthread_cond_broadcast(&pm->cv);
                pthread_mutex_unlock(&pm->mu);
            }
            dbus_connection_flush(c);
            dbus_message_unref(m);
        }
    }
    dbus_connection_close(c);
    dbus_connection_unref(c);
    return NULL;
}

static bool wait_mock(PortalMock *pm, int min_creates, int min_binds, int min_closes, int ms) {
    struct timespec dl = deadline_ms(ms);
    pthread_mutex_lock(&pm->mu);
    while (!pm->ready || pm->create_calls < min_creates ||
           pm->bind_calls < min_binds || pm->close_calls < min_closes) {
        if (pthread_cond_timedwait(&pm->cv, &pm->mu, &dl) == ETIMEDOUT) break;
    }
    bool ok = pm->ready && pm->create_calls >= min_creates &&
              pm->bind_calls >= min_binds && pm->close_calls >= min_closes;
    pthread_mutex_unlock(&pm->mu);
    return ok;
}

static bool wait_status(ClientLog *cl, size_t want, int ms) {
    struct timespec dl = deadline_ms(ms);
    pthread_mutex_lock(&cl->mu);
    while (cl->n_evs < want) {
        if (pthread_cond_timedwait(&cl->cv, &cl->mu, &dl) == ETIMEDOUT) break;
    }
    bool ok = cl->n_evs >= want;
    pthread_mutex_unlock(&cl->mu);
    return ok;
}

static bool wait_fired(ClientLog *cl, size_t want, int ms) {
    struct timespec dl = deadline_ms(ms);
    pthread_mutex_lock(&cl->mu);
    while (cl->n_fired < want) {
        if (pthread_cond_timedwait(&cl->cv, &cl->mu, &dl) == ETIMEDOUT) break;
    }
    bool ok = cl->n_fired >= want;
    pthread_mutex_unlock(&cl->mu);
    return ok;
}

static void start_mock(PortalMock *pm, int inst_id, bool allow_replace,
                       uint32_t create_code, uint32_t bind_code, bool hold_create) {
    memset(pm, 0, sizeof(*pm));
    pthread_mutex_init(&pm->mu, NULL);
    pthread_cond_init(&pm->cv, NULL);
    pm->inst_id = inst_id;
    pm->allow_replace = allow_replace;
    pm->create_code = create_code;
    pm->bind_code = bind_code;
    snprintf(pm->bind_trigger, sizeof(pm->bind_trigger), "CTRL+space");
    pm->hold_create_resp = hold_create;
    assert(pthread_create(&pm->th, NULL, portal_thread, pm) == 0);
    assert(wait_mock(pm, 0, 0, 0, 2000));
}

static void stop_mock(PortalMock *pm) {
    pthread_mutex_lock(&pm->mu);
    pm->stop = true;
    pthread_mutex_unlock(&pm->mu);
    pthread_join(pm->th, NULL);
    pthread_cond_destroy(&pm->cv);
    pthread_mutex_destroy(&pm->mu);
}

static void test_stale_gen_suppressed(void) {
    ClientLog cl = { 0 };
    pthread_mutex_init(&cl.mu, NULL);
    pthread_cond_init(&cl.cv, NULL);
    SbHkPortal p = { 0 };
    pthread_mutex_init(&p.mu, NULL);
    p.gen = 3u;
    p.on_status = on_status;
    p.on_status_ctx = &cl;
    snprintf(p.summon_trigger, sizeof(p.summon_trigger), "Meta+K");
    sb_hk_portal_emit_status_ex(&p, 2u, 1u, true, "Alt+X");
    assert(cl.n_evs == 0u && strcmp(p.summon_trigger, "Meta+K") == 0);
    sb_hk_portal_emit_status(&p, 3u, 1u, false);
    assert(cl.n_evs == 1u && cl.evs[0].id == 1u && !cl.evs[0].bound && p.summon_trigger[0] == '\0');
    pthread_mutex_destroy(&p.mu);
    pthread_cond_destroy(&cl.cv);
    pthread_mutex_destroy(&cl.mu);
}

static void test_bind_responses(void) {
    ClientLog cl = { 0 };
    pthread_mutex_init(&cl.mu, NULL);
    pthread_cond_init(&cl.cv, NULL);
    PortalMock pm;
    start_mock(&pm, 0, false, 0u, 1u, false); // cancel

    SbHotkeyMgr mgr = { 0 };
    // 1. User cancels (Response 1) -> status(1, false) and session closed.
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_OPT));
    assert(wait_status(&cl, 1u, 2000) && wait_mock(&pm, 1, 1, 1, 2000));
    assert(cl.evs[0].id == 1u && !cl.evs[0].bound);

    // 2. Rebind declined (Response 2) -> fresh session, status(1, false), session closed.
    pthread_mutex_lock(&pm.mu);
    pm.bind_code = 2u;
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_CMD));
    assert(wait_status(&cl, 2u, 2000) && wait_mock(&pm, 2, 2, 2, 2000));
    assert(cl.evs[1].id == 1u && !cl.evs[1].bound);

    // 3. Rebind approved (Response 0 with sb-1) -> status(1, true).
    pthread_mutex_lock(&pm.mu);
    pm.bind_code = 0u;
    pm.bind_empty_shortcuts = false;
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_CMD));
    assert(wait_status(&cl, 3u, 2000));
    assert(cl.evs[2].id == 1u && cl.evs[2].bound);

    // 4. Response 0 with empty shortcuts array -> status(1, false).
    pthread_mutex_lock(&pm.mu);
    pm.bind_code = 0u;
    pm.bind_empty_shortcuts = true;
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_OPT));
    assert(wait_status(&cl, 4u, 2000) && wait_mock(&pm, 4, 4, 3, 2000));
    assert(cl.evs[3].id == 1u && !cl.evs[3].bound);

    // 5. CreateSession refused (Response 2) -> status(1, false).
    pthread_mutex_lock(&pm.mu);
    pm.create_code = 2u;
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_CMD));
    assert(wait_status(&cl, 5u, 2000) && wait_mock(&pm, 5, 4, 4, 2000));
    assert(cl.evs[4].id == 1u && !cl.evs[4].bound);

    sb_hk_portal_destroy(mgr.portal);
    stop_mock(&pm);
    pthread_cond_destroy(&cl.cv);
    pthread_mutex_destroy(&cl.mu);
}

static void test_portal_restart_and_session_closed(void) {
    DBusError err;
    dbus_error_init(&err);
    DBusConnection *sender = dbus_bus_get_private(DBUS_BUS_SESSION, &err);
    assert(sender && !dbus_error_is_set(&err));
    dbus_connection_set_exit_on_disconnect(sender, FALSE);

    ClientLog cl = { 0 };
    pthread_mutex_init(&cl.mu, NULL);
    pthread_cond_init(&cl.cv, NULL);

    PortalMock p1, p2, p3, p4, p5, p6, p7, p8;
    start_mock(&p1, 1, true, 0u, 0u, false);

    SbHotkeyMgr mgr = { 0 };
    assert(sb_hk_portal_register_ex(&mgr, NULL, on_fire, &cl, on_status, &cl, 1u, 49u, UI_MOD_OPT));
    assert(sb_hk_portal_register_ex(&mgr, NULL, on_fire, &cl, on_status, &cl, 100u, 40u, UI_MOD_CMD | UI_MOD_OPT));
    assert(wait_mock(&p1, 1, 1, 0, 2000) && wait_status(&cl, 1u, 2000));
    assert(cl.evs[cl.n_evs - 1u].bound);
    char ses1[256];
    pthread_mutex_lock(&p1.mu);
    assert(p1.last_bound_count == 2);
    snprintf(ses1, sizeof(ses1), "%s", p1.last_session);
    pthread_mutex_unlock(&p1.mu);

    emit_activated(sender, ses1, "sb-1");
    assert(wait_fired(&cl, 1u, 2000) && cl.fired[0] == 1u);

    // 1. Portal exits (TERM/SEGV): marks unbound immediately and ignores stale session.
    size_t ev_base = cl.n_evs;
    stop_mock(&p1);
    assert(wait_status(&cl, ev_base + 1u, 2000));
    assert(cl.evs[ev_base].id == 1u && !cl.evs[ev_base].bound);
    emit_activated(sender, ses1, "sb-1");
    sleep_ms(50);
    assert(cl.n_fired == 1u);

    // New portal owner arrives: re-creates session and re-binds both shortcuts without calling Close.
    start_mock(&p2, 2, true, 0u, 0u, false);
    assert(wait_mock(&p2, 1, 1, 0, 2000) && wait_status(&cl, ev_base + 2u, 2000));
    assert(cl.evs[ev_base + 1u].id == 1u && cl.evs[ev_base + 1u].bound);
    char ses2[256];
    pthread_mutex_lock(&p2.mu);
    assert(p2.close_calls == 0 && p2.last_bound_count == 2);
    snprintf(ses2, sizeof(ses2), "%s", p2.last_session);
    pthread_mutex_unlock(&p2.mu);
    assert(strcmp(ses1, ses2) != 0);

    emit_activated(sender, ses1, "sb-1");
    emit_activated(sender, ses2, "sb-1");
    emit_activated(sender, ses2, "sb-100");
    assert(wait_fired(&cl, 3u, 2000));
    assert(cl.fired[1] == 1u && cl.fired[2] == 100u);

    // 2. Atomic owner replacement (:1.x -> :1.y): drops old session, reports false then true.
    ev_base = cl.n_evs;
    start_mock(&p3, 3, true, 0u, 0u, false);
    assert(wait_mock(&p3, 1, 1, 0, 2000) && wait_status(&cl, ev_base + 2u, 2000));
    assert(!cl.evs[ev_base].bound && cl.evs[ev_base + 1u].bound);
    char ses3[256];
    pthread_mutex_lock(&p3.mu);
    assert(p3.close_calls == 0 && p3.last_bound_count == 2);
    snprintf(ses3, sizeof(ses3), "%s", p3.last_session);
    pthread_mutex_unlock(&p3.mu);
    stop_mock(&p2);
    emit_activated(sender, ses3, "sb-1");
    assert(wait_fired(&cl, 4u, 2000) && cl.fired[3] == 1u);

    // 3. Restarted portal fails CreateSession: reports unbound and does not loop.
    ev_base = cl.n_evs;
    stop_mock(&p3);
    assert(wait_status(&cl, ev_base + 1u, 2000) && !cl.evs[ev_base].bound);
    start_mock(&p4, 4, true, 2u, 0u, false);
    assert(wait_mock(&p4, 1, 0, 0, 2000) && wait_status(&cl, ev_base + 2u, 2000));
    assert(!cl.evs[ev_base + 1u].bound);
    sleep_ms(150);
    pthread_mutex_lock(&p4.mu);
    assert(p4.create_calls == 1 && p4.bind_calls == 0);
    pthread_mutex_unlock(&p4.mu);

    // Restarted portal fails BindShortcuts: closes session, reports unbound, does not loop.
    ev_base = cl.n_evs;
    stop_mock(&p4);
    start_mock(&p5, 5, true, 0u, 2u, false);
    assert(wait_mock(&p5, 1, 1, 1, 2000) && wait_status(&cl, ev_base + 1u, 2000));
    assert(!cl.evs[ev_base].bound);
    sleep_ms(150);
    pthread_mutex_lock(&p5.mu);
    assert(p5.create_calls == 1 && p5.bind_calls == 1);
    pthread_mutex_unlock(&p5.mu);

    // 4. Session.Closed: unrelated path ignored; active path clears handle, marks unbound, no loop.
    ev_base = cl.n_evs;
    stop_mock(&p5);
    start_mock(&p6, 6, true, 0u, 0u, false);
    assert(wait_mock(&p6, 1, 1, 0, 2000) && wait_status(&cl, ev_base + 1u, 2000));
    assert(cl.evs[ev_base].bound);
    char ses6[256];
    pthread_mutex_lock(&p6.mu);
    snprintf(ses6, sizeof(ses6), "%s", p6.last_session);
    pthread_mutex_unlock(&p6.mu);

    emit_session_closed(sender, "/org/freedesktop/portal/desktop/session/other/99");
    emit_activated(sender, ses6, "sb-1");
    assert(wait_fired(&cl, 5u, 2000) && cl.n_evs == ev_base + 1u);

    emit_session_closed(sender, ses6);
    assert(wait_status(&cl, ev_base + 2u, 2000) && !cl.evs[ev_base + 1u].bound);
    emit_activated(sender, ses6, "sb-1");
    sleep_ms(150);
    assert(cl.n_fired == 5u);
    pthread_mutex_lock(&p6.mu);
    assert(p6.create_calls == 1 && p6.close_calls == 0);
    pthread_mutex_unlock(&p6.mu);

    // 5. Portal dies while CreateSession is in flight: recovers without waiting for the 5s TTL.
    ev_base = cl.n_evs;
    stop_mock(&p6);
    start_mock(&p7, 7, true, 0u, 0u, true);
    assert(wait_mock(&p7, 1, 0, 0, 2000));
    stop_mock(&p7);
    assert(wait_status(&cl, ev_base + 1u, 2000) && !cl.evs[ev_base].bound);
    start_mock(&p8, 8, true, 0u, 0u, false);
    assert(wait_mock(&p8, 1, 1, 0, 2000) && wait_status(&cl, ev_base + 2u, 2000));
    assert(cl.evs[ev_base + 1u].bound);

    sb_hk_portal_destroy(mgr.portal);
    stop_mock(&p8);
    dbus_connection_close(sender);
    dbus_connection_unref(sender);
    pthread_cond_destroy(&cl.cv);
    pthread_mutex_destroy(&cl.mu);
}

static void emit_shortcuts_changed(DBusConnection *c, const char *session,
                                   const char *sid, const char *trigger, bool include_trigger) {
    DBusMessage *sig = dbus_message_new_signal(SB_PORTAL_OBJ_PATH, SB_PORTAL_GS_IFACE, "ShortcutsChanged");
    assert(sig != NULL);
    DBusMessageIter it, arr, st, sdict, sent, svar;
    dbus_message_iter_init_append(sig, &it);
    dbus_message_iter_append_basic(&it, DBUS_TYPE_OBJECT_PATH, &session);
    dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "(sa{sv})", &arr);
    dbus_message_iter_open_container(&arr, DBUS_TYPE_STRUCT, NULL, &st);
    dbus_message_iter_append_basic(&st, DBUS_TYPE_STRING, &sid);
    dbus_message_iter_open_container(&st, DBUS_TYPE_ARRAY, "{sv}", &sdict);
    if (include_trigger) {
        const char *tk = "trigger_description";
        dbus_message_iter_open_container(&sdict, DBUS_TYPE_DICT_ENTRY, NULL, &sent);
        dbus_message_iter_append_basic(&sent, DBUS_TYPE_STRING, &tk);
        dbus_message_iter_open_container(&sent, DBUS_TYPE_VARIANT, "s", &svar);
        dbus_message_iter_append_basic(&svar, DBUS_TYPE_STRING, &trigger);
        dbus_message_iter_close_container(&sent, &svar);
        dbus_message_iter_close_container(&sdict, &sent);
    }
    dbus_message_iter_close_container(&st, &sdict);
    dbus_message_iter_close_container(&arr, &st);
    dbus_message_iter_close_container(&it, &arr);
    dbus_connection_send(c, sig, NULL);
    dbus_connection_flush(c);
    dbus_message_unref(sig);
}

static void assert_trigger_eq(SbHotkeyMgr *mgr, const char *want) {
    uint8_t buf[256] = { 0 };
    uint64_t n = sb_hk_portal_read_summon_trigger(mgr, buf, sizeof(buf) - 1u);
    buf[n] = '\0';
    assert(n == strlen(want) && strcmp((const char *)buf, want) == 0);
}

static void test_assigned_trigger_and_shortcuts_changed(void) {
    DBusError err;
    dbus_error_init(&err);
    DBusConnection *sender = dbus_bus_get_private(DBUS_BUS_SESSION, &err);
    assert(sender && !dbus_error_is_set(&err));
    dbus_connection_set_exit_on_disconnect(sender, FALSE);

    ClientLog cl = { 0 };
    pthread_mutex_init(&cl.mu, NULL);
    pthread_cond_init(&cl.cv, NULL);
    PortalMock pm;
    start_mock(&pm, 90, false, 0u, 0u, false);
    pthread_mutex_lock(&pm.mu);
    snprintf(pm.bind_trigger, sizeof(pm.bind_trigger), "Meta+K");
    pthread_mutex_unlock(&pm.mu);

    SbHotkeyMgr mgr = { 0 };
    // 1. User picks Meta+K in the portal dialog instead of requested Alt+Space.
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_OPT));
    assert(wait_status(&cl, 1u, 2000) && cl.evs[0].bound);
    assert_trigger_eq(&mgr, "Meta+K");

    char ses[256];
    pthread_mutex_lock(&pm.mu);
    snprintf(ses, sizeof(ses), "%s", pm.last_session);
    pthread_mutex_unlock(&pm.mu);

    // 2. Unrelated session and unrelated shortcut id are ignored.
    emit_shortcuts_changed(sender, "/org/freedesktop/portal/desktop/session/other/1", "sb-1", "Alt+X", true);
    emit_shortcuts_changed(sender, ses, "sb-100", "", true);
    sleep_ms(50);
    assert(cl.n_evs == 1u);
    assert_trigger_eq(&mgr, "Meta+K");

    // 3. ShortcutsChanged reassigns sb-1 (trimmed).
    emit_shortcuts_changed(sender, ses, "sb-1", "  Ctrl+Alt+K \n", true);
    assert(wait_status(&cl, 2u, 2000) && cl.evs[1].bound);
    assert_trigger_eq(&mgr, "Ctrl+Alt+K");

    // 4. ShortcutsChanged clears sb-1 -> unbound and empty trigger.
    emit_shortcuts_changed(sender, ses, "sb-1", "", true);
    assert(wait_status(&cl, 3u, 2000) && !cl.evs[2].bound);
    assert_trigger_eq(&mgr, "");

    // 5. ShortcutsChanged restores Alt+Space on the same open session.
    emit_shortcuts_changed(sender, ses, "sb-1", "Alt+Space", true);
    assert(wait_status(&cl, 4u, 2000) && cl.evs[3].bound);
    assert_trigger_eq(&mgr, "Alt+Space");

    // 6. Client requests Ctrl+Space, portal keeps stored Alt+Space.
    pthread_mutex_lock(&pm.mu);
    snprintf(pm.bind_trigger, sizeof(pm.bind_trigger), "Alt+Space");
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_CMD));
    assert(wait_status(&cl, 5u, 2000) && cl.evs[4].bound);
    assert_trigger_eq(&mgr, "Alt+Space");

    // 7. BindShortcuts returns code 0 with empty trigger_description -> unbound, session stays open.
    pthread_mutex_lock(&pm.mu);
    pm.bind_trigger[0] = '\0';
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_OPT));
    assert(wait_status(&cl, 6u, 2000) && !cl.evs[5].bound);
    assert_trigger_eq(&mgr, "");
    pthread_mutex_lock(&pm.mu);
    snprintf(ses, sizeof(ses), "%s", pm.last_session);
    pthread_mutex_unlock(&pm.mu);
    emit_shortcuts_changed(sender, ses, "sb-1", "Meta+K", true);
    assert(wait_status(&cl, 7u, 2000) && cl.evs[6].bound);
    assert_trigger_eq(&mgr, "Meta+K");

    // 8. BindShortcuts omits trigger_description -> bound with empty override.
    pthread_mutex_lock(&pm.mu);
    pm.bind_omit_trigger = true;
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_OPT));
    assert(wait_status(&cl, 8u, 2000) && cl.evs[7].bound);
    assert_trigger_eq(&mgr, "");

    // 9. Unregister clears any stored trigger.
    pthread_mutex_lock(&pm.mu);
    pm.bind_omit_trigger = false;
    snprintf(pm.bind_trigger, sizeof(pm.bind_trigger), "Meta+K");
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, NULL, NULL, on_status, &cl, 1u, 49u, UI_MOD_CMD));
    assert(wait_status(&cl, 9u, 2000) && cl.evs[8].bound);
    assert_trigger_eq(&mgr, "Meta+K");
    assert(sb_hk_portal_unregister(&mgr, 1u));
    assert_trigger_eq(&mgr, "");

    sb_hk_portal_destroy(mgr.portal);
    stop_mock(&pm);
    dbus_connection_close(sender);
    dbus_connection_unref(sender);
    pthread_cond_destroy(&cl.cv);
    pthread_mutex_destroy(&cl.mu);
}
static void test_hyprland_portal_bind(void) {
    assert(!sb_hk_portal_desktop_has_hyprland(NULL));
    assert(!sb_hk_portal_desktop_has_hyprland(""));
    assert(!sb_hk_portal_desktop_has_hyprland("KDE"));
    assert(!sb_hk_portal_desktop_has_hyprland("Hyprland2:GNOME"));
    assert(sb_hk_portal_desktop_has_hyprland("Hyprland"));
    assert(sb_hk_portal_desktop_has_hyprland("uwsm: hyprland :wlroots"));

    assert(setenv("HYPRLAND_INSTANCE_SIGNATURE", "test-hypr-sig", 1) == 0);
    assert(setenv("XDG_CURRENT_DESKTOP", "Hyprland", 1) == 0);

    DBusError err;
    dbus_error_init(&err);
    DBusConnection *sender = dbus_bus_get_private(DBUS_BUS_SESSION, &err);
    assert(sender && !dbus_error_is_set(&err));
    dbus_connection_set_exit_on_disconnect(sender, FALSE);

    ClientLog cl = { 0 };
    pthread_mutex_init(&cl.mu, NULL);
    pthread_cond_init(&cl.cv, NULL);
    PortalMock pm;
    start_mock(&pm, 97, false, 0u, 0u, false);
    pthread_mutex_lock(&pm.mu);
    pm.bind_trigger[0] = '\0';
    pthread_mutex_unlock(&pm.mu);

    SbHotkeyMgr mgr = { 0 };
    // 1. Hyprland returns code 0 with empty trigger_description: unbound, session stays open,
    //    and Activated still fires for a user-configured global dispatcher bind (#917).
    assert(sb_hk_portal_register_ex(&mgr, NULL, on_fire, &cl, on_status, &cl, 1u, 49u, UI_MOD_OPT));
    assert(wait_status(&cl, 1u, 2000) && !cl.evs[0].bound);
    assert_trigger_eq(&mgr, "");
    char ses[256];
    pthread_mutex_lock(&pm.mu);
    assert(pm.close_calls == 0);
    snprintf(ses, sizeof(ses), "%s", pm.last_session);
    pthread_mutex_unlock(&pm.mu);
    emit_activated(sender, ses, "sb-1");
    assert(wait_fired(&cl, 1u, 2000) && cl.fired[0] == 1u);

    // 2. Omitted trigger_description on Hyprland (via XDG_CURRENT_DESKTOP alone) also stays unbound
    //    while keeping the session open for Activated.
    assert(unsetenv("HYPRLAND_INSTANCE_SIGNATURE") == 0);
    pthread_mutex_lock(&pm.mu);
    pm.bind_omit_trigger = true;
    pthread_mutex_unlock(&pm.mu);
    assert(sb_hk_portal_register_ex(&mgr, NULL, on_fire, &cl, on_status, &cl, 1u, 49u, UI_MOD_CMD));
    assert(wait_status(&cl, 2u, 2000) && !cl.evs[1].bound);
    assert_trigger_eq(&mgr, "");
    pthread_mutex_lock(&pm.mu);
    snprintf(ses, sizeof(ses), "%s", pm.last_session);
    pthread_mutex_unlock(&pm.mu);
    emit_activated(sender, ses, "sb-1");
    assert(wait_fired(&cl, 2u, 2000) && cl.fired[1] == 1u);

    // 3. ShortcutsChanged omitting trigger_description stays unbound; a non-empty one marks bound.
    emit_shortcuts_changed(sender, ses, "sb-1", "", false);
    assert(wait_status(&cl, 3u, 2000) && !cl.evs[2].bound);
    emit_shortcuts_changed(sender, ses, "sb-1", "Alt+Space", true);
    assert(wait_status(&cl, 4u, 2000) && cl.evs[3].bound);
    assert_trigger_eq(&mgr, "Alt+Space");

    sb_hk_portal_destroy(mgr.portal);
    stop_mock(&pm);
    dbus_connection_close(sender);
    dbus_connection_unref(sender);
    pthread_cond_destroy(&cl.cv);
    pthread_mutex_destroy(&cl.mu);
    assert(unsetenv("XDG_CURRENT_DESKTOP") == 0);
}

#include "hotkeys_portal_custom_test_cases.h"

int main(void) {
    assert(unsetenv("HYPRLAND_INSTANCE_SIGNATURE") == 0);
    assert(unsetenv("XDG_CURRENT_DESKTOP") == 0);
    test_stale_gen_suppressed();
    dbus_threads_init_default();
    test_bind_responses();
    test_portal_restart_and_session_closed();
    test_assigned_trigger_and_shortcuts_changed();
    test_hyprland_portal_bind();
    test_custom_hotkey_assigned_triggers();
    printf("hotkeys_portal_linux_test: PASS\n");
    return 0;
}
