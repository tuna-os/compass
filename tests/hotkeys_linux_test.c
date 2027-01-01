// Unit + optional live D-Bus / X11 tests for Linux global hotkeys (X11 grabs + XDG portal).
//
// Unit tests (no display, no D-Bus, no libdbus-1 DT_NEEDED):
//   clang -std=c11 -O2 -Wall -Wextra -Werror \
//     -Ilibs/gui2/linux -Ilibs/ui/mac -Ilibs/switchblade_host/mac \
//     tests/hotkeys_linux_test.c libs/gui2/linux/shell_linux_xkb.c \
//     $(pkg-config --cflags --libs xkbcommon xcb) -ldl -lpthread \
//     -o .build/hotkeys_linux_test && .build/hotkeys_linux_test
//
// Live X11 check (under a fresh Xvfb DISPLAY):
//   .build/hotkeys_linux_test --x11
//
// Live private dbus-daemon GlobalShortcuts portal test (uses dbus-1 for the mock portal only):
//   clang -std=c11 -O2 -Wall -Wextra -Werror -DSB_TEST_DBUS \
//     -Ilibs/gui2/linux -Ilibs/ui/mac -Ilibs/switchblade_host/mac \
//     tests/hotkeys_linux_test.c libs/gui2/linux/shell_linux_xkb.c \
//     $(pkg-config --cflags --libs xkbcommon xcb dbus-1) -ldl -lpthread \
//     -o .build/hotkeys_linux_dbus_test && .build/hotkeys_linux_dbus_test --dbus
#define _GNU_SOURCE
#include "shell_linux_internal.h"
#include "shell_linux_hotkeys_portal.h"
#include <assert.h>
#include <linux/input-event-codes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef SB_TEST_DBUS
#include <dbus/dbus.h>
_Static_assert(sizeof(SbDBusError) == sizeof(DBusError), "SbDBusError ABI mismatch");
_Static_assert(sizeof(SbDBusMessageIter) == sizeof(DBusMessageIter), "SbDBusMessageIter ABI mismatch");
_Static_assert(SB_DBUS_BUS_SESSION == DBUS_BUS_SESSION, "DBUS_BUS_SESSION mismatch");
_Static_assert(SB_DBUS_TYPE_STRUCT == DBUS_TYPE_STRUCT, "DBUS_TYPE_STRUCT mismatch");
_Static_assert(SB_DBUS_TYPE_DICT_ENTRY == DBUS_TYPE_DICT_ENTRY, "DBUS_TYPE_DICT_ENTRY mismatch");
#endif

#define KC(ev) ((uint32_t)(ev) + 8u)

static HostEvent g_evs[32];
static size_t    g_nev = 0;

void sb_sh_push_ev(LinuxShell *s, HostEvent ev) {
    (void)s;
    assert(g_nev < sizeof(g_evs) / sizeof(g_evs[0]));
    g_evs[g_nev++] = ev;
}

static void test_keycode_mapping(void) {
    assert(sb_hk_keysym_for_mac_keycode(0) == XKB_KEY_a);
    assert(sb_hk_keysym_for_mac_keycode(9) == XKB_KEY_v);
    assert(sb_hk_keysym_for_mac_keycode(40) == XKB_KEY_k);
    assert(sb_hk_keysym_for_mac_keycode(49) == XKB_KEY_space);
    assert(sb_hk_keysym_for_mac_keycode(36) == XKB_KEY_Return);
    assert(sb_hk_keysym_for_mac_keycode(76) == XKB_KEY_KP_Enter);
    assert(sb_hk_keysym_for_mac_keycode(48) == XKB_KEY_Tab);
    assert(sb_hk_keysym_for_mac_keycode(53) == XKB_KEY_Escape);
    assert(sb_hk_keysym_for_mac_keycode(51) == XKB_KEY_BackSpace);
    assert(sb_hk_keysym_for_mac_keycode(117) == XKB_KEY_Delete);
    assert(sb_hk_keysym_for_mac_keycode(122) == XKB_KEY_F1);
    assert(sb_hk_keysym_for_mac_keycode(111) == XKB_KEY_F12);
    assert(sb_hk_keysym_for_mac_keycode(90) == XKB_KEY_F20);
    assert(sb_hk_keysym_for_mac_keycode(123) == XKB_KEY_Left);
    assert(sb_hk_keysym_for_mac_keycode(126) == XKB_KEY_Up);

    // Modifier-only and out-of-range keycodes are rejected.
    for (uint64_t kc = 54; kc <= 62; kc++) {
        assert(sb_hk_keysym_for_mac_keycode(kc) == XKB_KEY_NoSymbol);
    }
    assert(sb_hk_keysym_for_mac_keycode(71) == XKB_KEY_NoSymbol);
    assert(sb_hk_keysym_for_mac_keycode(128) == XKB_KEY_NoSymbol);
    assert(sb_hk_keysym_for_mac_keycode(UINT64_MAX) == XKB_KEY_NoSymbol);

    // Every mapped Carbon keycode round-trips cleanly.
    uint32_t mapped = 0;
    for (uint32_t kc = 0; kc < 128u; kc++) {
        xkb_keysym_t sym = sb_hk_keysym_for_mac_keycode(kc);
        if (sym == XKB_KEY_NoSymbol) continue;
        assert(sb_hk_mac_keycode_for_sym(sym, 0u) == kc);
        mapped++;
    }
    assert(mapped >= 90u);

    assert(sb_hk_mac_keycode_for_sym(XKB_KEY_K, 0u) == 40u);
    assert(sb_hk_mac_keycode_for_sym(XKB_KEY_ISO_Left_Tab, 0u) == 48u);
    assert(sb_hk_mac_keycode_for_sym(XKB_KEY_ampersand, '1') == 18u);
    assert(sb_hk_mac_keycode_for_sym(XKB_KEY_Cyrillic_ka, 'k') == 40u);
    assert(sb_hk_mac_keycode_for_sym(XKB_KEY_XF86AudioMute, 0u) == SB_HK_KEYCODE_NONE);
}

static void test_modifier_mapping(void) {
    assert(sb_hk_mods_to_xcb(0u) == 0u);
    assert(sb_hk_mods_to_xcb(UI_MOD_CMD) == XCB_MOD_MASK_CONTROL);
    assert(sb_hk_mods_to_xcb(UI_MOD_SHIFT) == XCB_MOD_MASK_SHIFT);
    assert(sb_hk_mods_to_xcb(UI_MOD_OPT) == XCB_MOD_MASK_1);
    assert(sb_hk_mods_to_xcb(UI_MOD_CTRL) == XCB_MOD_MASK_4);
    assert(sb_hk_mods_to_xcb(UI_MOD_CMD | UI_MOD_OPT) == (XCB_MOD_MASK_CONTROL | XCB_MOD_MASK_1));

    // Recorder mod mapping is a bijection keeping Ctrl, Super, and Ctrl+Super distinct.
    assert(sb_hk_recorder_mods(UI_MOD_CTRL) == UI_MOD_CMD);
    assert(sb_hk_recorder_mods(UI_MOD_CMD) == UI_MOD_CTRL);
    assert(sb_hk_recorder_mods(UI_MOD_CMD | UI_MOD_CTRL) == (UI_MOD_CMD | UI_MOD_CTRL));
    assert(sb_hk_recorder_mods(UI_MOD_CTRL | UI_MOD_OPT | UI_MOD_SHIFT) ==
           (UI_MOD_CMD | UI_MOD_OPT | UI_MOD_SHIFT));
    for (uint32_t m = 0; m < 16u; m++) {
        assert(sb_hk_recorder_mods(sb_hk_recorder_mods(m)) == m);
    }

    assert(sb_hk_xcb_state_to_mods(XCB_MOD_MASK_CONTROL | XCB_MOD_MASK_1) == (UI_MOD_CTRL | UI_MOD_OPT));
    assert(sb_hk_xcb_state_to_mods(XCB_MOD_MASK_4 | XCB_MOD_MASK_SHIFT) == (UI_MOD_CMD | UI_MOD_SHIFT));

    assert(sb_hk_lock_combo(0) == 0u);
    assert(sb_hk_lock_combo(1) == XCB_MOD_MASK_LOCK);
    assert(sb_hk_lock_combo(2) == XCB_MOD_MASK_2);
    assert(sb_hk_lock_combo(3) == (XCB_MOD_MASK_LOCK | XCB_MOD_MASK_2));
}

static void test_xdg_triggers(void) {
    char buf[64];
    assert(sb_hk_format_xdg_trigger(40, UI_MOD_CMD | UI_MOD_OPT, buf, sizeof(buf)));
    assert(strcmp(buf, "CTRL+ALT+k") == 0);
    assert(sb_hk_format_xdg_trigger(49, UI_MOD_CTRL, buf, sizeof(buf)));
    assert(strcmp(buf, "LOGO+space") == 0);
    assert(sb_hk_format_xdg_trigger(9, UI_MOD_CMD | UI_MOD_SHIFT, buf, sizeof(buf)));
    assert(strcmp(buf, "CTRL+SHIFT+v") == 0);
    assert(sb_hk_format_xdg_trigger(111, 0u, buf, sizeof(buf)));
    assert(strcmp(buf, "F12") == 0);
    assert(sb_hk_format_xdg_trigger(123, SB_HK_MOD_MASK, buf, sizeof(buf)));
    assert(strcmp(buf, "CTRL+ALT+SHIFT+LOGO+Left") == 0);
    assert(sb_hk_format_xdg_trigger(116, UI_MOD_OPT, buf, sizeof(buf)));
    assert(strcmp(buf, "ALT+Page_Up") == 0);

    // Too-small buffer and invalid keycodes fail cleanly.
    char tiny[6];
    assert(!sb_hk_format_xdg_trigger(40, UI_MOD_CMD | UI_MOD_OPT, tiny, sizeof(tiny)));
    assert(tiny[0] == '\0');
    assert(!sb_hk_format_xdg_trigger(55, UI_MOD_CMD, buf, sizeof(buf)));
    assert(!sb_hk_format_xdg_trigger(200, UI_MOD_CMD, buf, sizeof(buf)));
}

static struct xkb_keymap *make_keymap(struct xkb_context *ctx, const char *layout) {
    struct xkb_rule_names rn = { .rules = "evdev", .model = "pc105", .layout = layout };
    struct xkb_keymap *m = xkb_keymap_new_from_names(ctx, &rn, XKB_KEYMAP_COMPILE_NO_FLAGS);
    assert(m != NULL);
    return m;
}

static void test_xkb_push_keycode_and_recorder_mods(struct xkb_context *ctx) {
    LinuxShell s;
    memset(&s, 0, sizeof(s));
    s.xkb_ctx = ctx;
    s.xkb_map = make_keymap(ctx, "us");
    s.xkb_st = xkb_state_new(s.xkb_map);
    assert(s.xkb_st != NULL);

    // Normal mode: Ctrl+Alt+K -> a='k', b=40 (Carbon k), mods=CMD|OPT.
    g_nev = 0;
    sb_sh_push_xkb_key(&s, KC(KEY_K), UI_MOD_CTRL | UI_MOD_OPT, true, false);
    assert(g_nev == 1 && g_evs[0].kind == GUI2_EV_KEY);
    assert(g_evs[0].a == 'k' && g_evs[0].b == 40 && g_evs[0].mods == (UI_MOD_CMD | UI_MOD_OPT));

    // Ctrl+Tab carries b=48 (not 0/'a'), so the recorder marks it Unsupported.
    g_nev = 0;
    sb_sh_push_xkb_key(&s, KC(KEY_TAB), UI_MOD_CTRL, true, false);
    assert(g_nev == 1 && g_evs[0].a == 9 && g_evs[0].b == 48);

    // Alt+Space -> b=49, F5 -> b=96.
    g_nev = 0;
    sb_sh_push_xkb_key(&s, KC(KEY_SPACE), UI_MOD_OPT, true, false);
    assert(g_nev == 1 && g_evs[0].a == 32 && g_evs[0].b == 49);
    g_nev = 0;
    sb_sh_push_xkb_key(&s, KC(KEY_F5), 0u, true, false);
    assert(g_nev == 1 && g_evs[0].b == 96);

    // Ctrl+Shift+= (sym=plus) falls back to level-0 '=' -> b=24.
    xkb_state_update_mask(s.xkb_st, XCB_MOD_MASK_SHIFT | XCB_MOD_MASK_CONTROL, 0, 0, 0, 0, 0);
    g_nev = 0;
    sb_sh_push_xkb_key(&s, KC(KEY_EQUAL), UI_MOD_CTRL | UI_MOD_SHIFT, true, false);
    assert(g_nev == 1 && g_evs[0].b == 24);
    xkb_state_update_mask(s.xkb_st, 0, 0, 0, 0, 0, 0);

    // Recorder mode distinguishes Ctrl+K, Super+K, and Ctrl+Super+K.
    s.hk_recording = true;
    g_nev = 0;
    sb_sh_push_xkb_key(&s, KC(KEY_K), UI_MOD_CTRL, true, false);
    sb_sh_push_xkb_key(&s, KC(KEY_K), UI_MOD_CMD, true, false);
    sb_sh_push_xkb_key(&s, KC(KEY_K), UI_MOD_CMD | UI_MOD_CTRL, true, false);
    assert(g_nev == 3);
    assert(g_evs[0].mods == UI_MOD_CMD);
    assert(g_evs[1].mods == UI_MOD_CTRL);
    assert(g_evs[2].mods == (UI_MOD_CMD | UI_MOD_CTRL));

    xkb_state_unref(s.xkb_st);
    xkb_keymap_unref(s.xkb_map);
}

typedef struct {
    uint8_t  kc;
    uint16_t mods;
} MockGrab;

typedef struct {
    MockGrab active[256];
    size_t   n;
    bool     has_fail;
    uint8_t  fail_kc;
    uint16_t fail_mods;
    int      flushes;
} MockX11;

static bool mock_has(const MockX11 *m, uint8_t kc, uint16_t mods) {
    for (size_t i = 0; i < m->n; i++) {
        if (m->active[i].kc == kc && m->active[i].mods == mods) return true;
    }
    return false;
}

static bool mock_grab(void *ctx, uint8_t kc, uint16_t mods) {
    MockX11 *m = (MockX11 *)ctx;
    if (m->has_fail && m->fail_kc == kc && m->fail_mods == mods) return false;
    // Match X11 GrabKey: a same-client grab on the same window replaces the prior grab.
    if (mock_has(m, kc, mods)) return true;
    assert(m->n < 256u);
    m->active[m->n++] = (MockGrab){ .kc = kc, .mods = mods };
    return true;
}

static unsigned mock_count_locks(const MockX11 *m, uint8_t kc, uint16_t mods) {
    unsigned sum = 0u;
    for (uint32_t c = 0u; c < 4u; c++) {
        if (mock_has(m, kc, (uint16_t)(mods | sb_hk_lock_combo(c)))) sum++;
    }
    return sum;
}

static void mock_ungrab(void *ctx, uint8_t kc, uint16_t mods) {
    MockX11 *m = (MockX11 *)ctx;
    for (size_t i = 0; i < m->n; i++) {
        if (m->active[i].kc == kc && m->active[i].mods == mods) {
            m->active[i] = m->active[--m->n];
            return;
        }
    }
    assert(!"ungrab of non-grabbed (kc, mods)");
}

static void mock_flush(void *ctx) { ((MockX11 *)ctx)->flushes++; }

static void test_x11_grabs_and_regrab(struct xkb_context *ctx) {
    struct xkb_keymap *us = make_keymap(ctx, "us");
    struct xkb_keymap *fr = make_keymap(ctx, "fr");
    MockX11 mx;
    memset(&mx, 0, sizeof(mx));
    SbHkX11Ops ops = { .grab = mock_grab, .ungrab = mock_ungrab, .flush = mock_flush, .ctx = &mx };
    SbHotkeyMgr mgr;
    memset(&mgr, 0, sizeof(mgr));

    // Invalid registrations fail honestly without grabbing.
    assert(!sb_hk_x11_register(&mgr, &ops, us, 0, 40, UI_MOD_CMD));
    assert(!sb_hk_x11_register(&mgr, &ops, us, (uint64_t)UINT32_MAX + 1u, 40, UI_MOD_CMD));
    assert(!sb_hk_x11_register(&mgr, &ops, us, 100, 55, UI_MOD_CMD));
    assert(!sb_hk_x11_register(&mgr, &ops, us, 100, 200, UI_MOD_CMD));
    assert(!sb_hk_x11_register(&mgr, &ops, NULL, 100, 40, UI_MOD_CMD));
    assert(mx.n == 0u);

    // Register Ctrl+Alt+K (id 100): grabs all 4 lock-mask combos on KEY_K.
    uint16_t ca = (uint16_t)(XCB_MOD_MASK_CONTROL | XCB_MOD_MASK_1);
    assert(sb_hk_x11_register(&mgr, &ops, us, 100, 40, UI_MOD_CMD | UI_MOD_OPT));
    assert(mx.n == 4u);
    for (uint32_t c = 0; c < 4u; c++) {
        assert(mock_has(&mx, (uint8_t)KC(KEY_K), (uint16_t)(ca | sb_hk_lock_combo(c))));
    }

    // Matching root-window KeyPress across all 4 lock combos + XKB group bits.
    const xcb_window_t root = 0x100u, win = 0x200u;
    uint32_t out_id = 0u;
    for (uint32_t c = 0; c < 4u; c++) {
        xcb_key_press_event_t kp = {
            .event = root,
            .detail = (uint8_t)KC(KEY_K),
            .state = (uint16_t)(ca | sb_hk_lock_combo(c) | (1u << 13)),
        };
        assert(sb_hk_x11_handle_key_press(&mgr, &kp, root, false, &out_id));
        assert(out_id == 100u);
    }
    // Non-root event is not consumed; wrong modifier on root is consumed with id=0.
    xcb_key_press_event_t kp_win = { .event = win, .detail = (uint8_t)KC(KEY_K), .state = ca };
    assert(!sb_hk_x11_handle_key_press(&mgr, &kp_win, root, false, &out_id) && out_id == 0u);
    xcb_key_press_event_t kp_bad = { .event = root, .detail = (uint8_t)KC(KEY_K), .state = XCB_MOD_MASK_1 };
    assert(sb_hk_x11_handle_key_press(&mgr, &kp_bad, root, false, &out_id) && out_id == 0u);

    // Partial BadAccess on combo #2 (Mod2) rolls back combos #0 and #1 cleanly.
    uint16_t cs = (uint16_t)(XCB_MOD_MASK_CONTROL | XCB_MOD_MASK_SHIFT);
    mx.has_fail = true;
    mx.fail_kc = (uint8_t)KC(KEY_V);
    mx.fail_mods = (uint16_t)(cs | XCB_MOD_MASK_2);
    assert(!sb_hk_x11_register(&mgr, &ops, us, 101, 9, UI_MOD_CMD | UI_MOD_SHIFT));
    assert(mx.n == 4u);
    assert(!sb_hk_x11_unregister(&mgr, &ops, 101));

    // Replacing id 100 with a conflicting chord restores the original Ctrl+Alt+K grab.
    assert(!sb_hk_x11_register(&mgr, &ops, us, 100, 9, UI_MOD_CMD | UI_MOD_SHIFT));
    assert(mx.n == 4u && mock_has(&mx, (uint8_t)KC(KEY_K), ca));

    // Replacing id 100 with a free chord swaps the 4 grabs.
    mx.has_fail = false;
    assert(sb_hk_x11_register(&mgr, &ops, us, 100, 9, UI_MOD_CMD | UI_MOD_SHIFT));
    assert(mx.n == 4u && mock_has(&mx, (uint8_t)KC(KEY_V), cs));
    assert(!mock_has(&mx, (uint8_t)KC(KEY_K), ca));

    // Recorder pause ungrabs and suppresses firing, yet register still probes BadAccess.
    sb_hk_x11_set_recording(&mgr, &ops, us, true);
    assert(mx.n == 0u);
    xcb_key_press_event_t kp_v = { .event = root, .detail = (uint8_t)KC(KEY_V), .state = cs };
    assert(sb_hk_x11_handle_key_press(&mgr, &kp_v, root, true, &out_id) && out_id == 0u);

    mx.has_fail = true;
    mx.fail_kc = (uint8_t)KC(KEY_K);
    mx.fail_mods = ca;
    assert(!sb_hk_x11_register(&mgr, &ops, us, 102, 40, UI_MOD_CMD | UI_MOD_OPT));
    mx.has_fail = false;
    assert(sb_hk_x11_register(&mgr, &ops, us, 102, 40, UI_MOD_CMD | UI_MOD_OPT));
    xcb_key_press_event_t kp_k = { .event = root, .detail = (uint8_t)KC(KEY_K), .state = ca };
    assert(sb_hk_x11_handle_key_press(&mgr, &kp_k, root, true, &out_id) && out_id == 0u);

    // Resuming recorder re-grabs paused slot 100 and fires both 100 and 102.
    sb_hk_x11_set_recording(&mgr, &ops, us, false);
    assert(mx.n == 8u);
    assert(sb_hk_x11_handle_key_press(&mgr, &kp_v, root, false, &out_id) && out_id == 100u);
    assert(sb_hk_x11_handle_key_press(&mgr, &kp_k, root, false, &out_id) && out_id == 102u);

    // Keymap reload: US -> FR AZERTY moves 'a' from KEY_A to KEY_Q, and '1' resolves on level 1.
    assert(sb_hk_x11_register(&mgr, &ops, us, 103, 0, UI_MOD_CMD | UI_MOD_OPT));
    assert(mock_has(&mx, (uint8_t)KC(KEY_A), ca));
    sb_hk_x11_regrab_ops(&mgr, &ops, fr);
    assert(!mock_has(&mx, (uint8_t)KC(KEY_A), ca));
    assert(mock_has(&mx, (uint8_t)KC(KEY_Q), ca));
    assert(sb_hk_x11_register(&mgr, &ops, fr, 104, 18, UI_MOD_CMD | UI_MOD_OPT));
    assert(mock_has(&mx, (uint8_t)KC(KEY_1), ca));

    // Unregister returns true once, false thereafter; ungrab_all clears everything.
    assert(sb_hk_x11_unregister(&mgr, &ops, 104));
    assert(!sb_hk_x11_unregister(&mgr, &ops, 104));
    sb_hk_x11_ungrab_all(&mgr, &ops);
    assert(mx.n == 0u);

    xkb_keymap_unref(fr);
    xkb_keymap_unref(us);
}

static void test_x11_swap_regrab_and_same_client_conflict(struct xkb_context *ctx) {
    struct xkb_keymap *us = make_keymap(ctx, "us");
    struct xkb_keymap *fr = make_keymap(ctx, "fr");
    const xcb_window_t root = 0x100u;
    const uint32_t ca_mods = UI_MOD_CMD | UI_MOD_OPT;
    const uint16_t ca = sb_hk_mods_to_xcb(ca_mods);

    // #708: US -> FR swaps A (KEY_A <-> KEY_Q) and Q; both keep all 4 lock combos in either order.
    for (int rev = 0; rev < 2; rev++) {
        MockX11 mx = { 0 };
        SbHkX11Ops ops = { .grab = mock_grab, .ungrab = mock_ungrab, .flush = mock_flush, .ctx = &mx };
        SbHotkeyMgr mgr = { 0 };
        uint32_t id_a = rev ? 101u : 100u, id_q = rev ? 100u : 101u;
        assert(sb_hk_x11_register(&mgr, &ops, us, 100, rev ? 12 : 0, ca_mods));
        assert(sb_hk_x11_register(&mgr, &ops, us, 101, rev ? 0 : 12, ca_mods));
        assert(mock_count_locks(&mx, (uint8_t)KC(KEY_A), ca) == 4u);
        assert(mock_count_locks(&mx, (uint8_t)KC(KEY_Q), ca) == 4u);

        sb_hk_x11_regrab_ops(&mgr, &ops, fr);
        assert(mx.n == 8u);
        assert(mock_count_locks(&mx, (uint8_t)KC(KEY_Q), ca) == 4u);
        assert(mock_count_locks(&mx, (uint8_t)KC(KEY_A), ca) == 4u);
        assert(mgr.slots[0].x11_grabbed && mgr.slots[1].x11_grabbed);

        uint32_t out_id = 0u;
        xcb_key_press_event_t kp_fr_a = { .event = root, .detail = (uint8_t)KC(KEY_Q), .state = ca };
        xcb_key_press_event_t kp_fr_q = { .event = root, .detail = (uint8_t)KC(KEY_A), .state = ca };
        assert(sb_hk_x11_handle_key_press(&mgr, &kp_fr_a, root, false, &out_id) && out_id == id_a);
        assert(sb_hk_x11_handle_key_press(&mgr, &kp_fr_q, root, false, &out_id) && out_id == id_q);

        // Swapping back FR -> US also preserves both bindings.
        sb_hk_x11_regrab_ops(&mgr, &ops, us);
        assert(mx.n == 8u);
        assert(sb_hk_x11_handle_key_press(&mgr, &kp_fr_q, root, false, &out_id) && out_id == id_a);
        assert(sb_hk_x11_handle_key_press(&mgr, &kp_fr_a, root, false, &out_id) && out_id == id_q);
        sb_hk_x11_ungrab_all(&mgr, &ops);
        assert(mx.n == 0u);
    }

    // #713: a second slot cannot claim an already-owned chord (active or paused while recording),
    // and replacing an existing slot with an owned chord keeps both prior bindings intact.
    MockX11 mx = { 0 };
    SbHkX11Ops ops = { .grab = mock_grab, .ungrab = mock_ungrab, .flush = mock_flush, .ctx = &mx };
    SbHotkeyMgr mgr = { 0 };
    assert(sb_hk_x11_register(&mgr, &ops, us, 1, 49, UI_MOD_OPT));
    assert(!sb_hk_x11_register(&mgr, &ops, us, 100, 49, UI_MOD_OPT));
    assert(sb_hk_x11_register(&mgr, &ops, us, 100, 14, ca_mods));
    assert(!sb_hk_x11_register(&mgr, &ops, us, 100, 49, UI_MOD_OPT));
    assert(mock_count_locks(&mx, (uint8_t)KC(KEY_SPACE), XCB_MOD_MASK_1) == 4u);
    assert(mock_count_locks(&mx, (uint8_t)KC(KEY_E), ca) == 4u);
    assert(sb_hk_x11_unregister(&mgr, &ops, 100));

    // Paused during recording: Summon (id 1) still blocks id 100 from taking Alt+Space.
    sb_hk_x11_set_recording(&mgr, &ops, us, true);
    assert(mx.n == 0u);
    assert(!sb_hk_x11_register(&mgr, &ops, us, 100, 49, UI_MOD_OPT));
    assert(mx.n == 0u);
    sb_hk_x11_set_recording(&mgr, &ops, us, false);
    assert(!sb_hk_x11_unregister(&mgr, &ops, 100));
    assert(mgr.slots[0].x11_grabbed && mock_count_locks(&mx, (uint8_t)KC(KEY_SPACE), XCB_MOD_MASK_1) == 4u);

    uint32_t out_id = 0u;
    xcb_key_press_event_t kp_sp = { .event = root, .detail = (uint8_t)KC(KEY_SPACE), .state = XCB_MOD_MASK_1 };
    assert(sb_hk_x11_handle_key_press(&mgr, &kp_sp, root, false, &out_id) && out_id == 1u);
    // Re-registering the same id with its own chord still succeeds.
    assert(sb_hk_x11_register(&mgr, &ops, us, 1, 49, UI_MOD_OPT));
    assert(mock_count_locks(&mx, (uint8_t)KC(KEY_SPACE), XCB_MOD_MASK_1) == 4u);

    // Keymap-reload collision: on FR AZERTY, ';' (41) and '.' (47) share KEY_COMMA (levels 0/1);
    // the second slot stays honestly ungrabbed so unregistering it cannot drop the first.
    assert(sb_hk_x11_register(&mgr, &ops, us, 101, 41, ca_mods));
    assert(sb_hk_x11_register(&mgr, &ops, us, 102, 47, ca_mods));
    sb_hk_x11_regrab_ops(&mgr, &ops, fr);
    int i101 = sb_hk_find_slot(&mgr, 101), i102 = sb_hk_find_slot(&mgr, 102);
    assert(i101 >= 0 && i102 >= 0);
    assert(mgr.slots[i101].x11_grabbed && !mgr.slots[i102].x11_grabbed);
    assert(sb_hk_x11_unregister(&mgr, &ops, 102));
    assert(mock_count_locks(&mx, mgr.slots[i101].kcs[0], ca) == 4u);
    sb_hk_x11_ungrab_all(&mgr, &ops);
    assert(mx.n == 0u);

    xkb_keymap_unref(fr);
    xkb_keymap_unref(us);
}

static void test_portal_offline_and_parse(void) {
    uint32_t id = 0u;
    assert(sb_hk_portal_parse_shortcut_id("sb-1", &id) && id == 1u);
    assert(sb_hk_portal_parse_shortcut_id("sb-100", &id) && id == 100u);
    assert(!sb_hk_portal_parse_shortcut_id("sb-0", &id));
    assert(!sb_hk_portal_parse_shortcut_id("sb-", &id));
    assert(!sb_hk_portal_parse_shortcut_id("sb-12x", &id));
    assert(!sb_hk_portal_parse_shortcut_id("other-1", &id));
    assert(!sb_hk_portal_parse_shortcut_id("sb-99999999999", &id));

    char *saved_bus = getenv("DBUS_SESSION_BUS_ADDRESS") ? strdup(getenv("DBUS_SESSION_BUS_ADDRESS")) : NULL;
    char *saved_rt  = getenv("XDG_RUNTIME_DIR") ? strdup(getenv("XDG_RUNTIME_DIR")) : NULL;

    unsetenv("DBUS_SESSION_BUS_ADDRESS");
    setenv("XDG_RUNTIME_DIR", "/nonexistent-sb-hk-runtime", 1);
    SbHotkeyMgr mgr;
    memset(&mgr, 0, sizeof(mgr));
    assert(!sb_hk_portal_register(&mgr, NULL, NULL, NULL, 100, 40, UI_MOD_CMD | UI_MOD_OPT));
    assert(mgr.portal == NULL);

    setenv("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent-sb-hk-bus", 1);
    assert(!sb_hk_portal_register(&mgr, "libdbus-1-missing-sb-test.so.99", NULL, NULL, 100, 40, UI_MOD_CMD | UI_MOD_OPT));
    sb_hk_portal_destroy(mgr.portal);

    if (saved_bus) { setenv("DBUS_SESSION_BUS_ADDRESS", saved_bus, 1); free(saved_bus); }
    else unsetenv("DBUS_SESSION_BUS_ADDRESS");
    if (saved_rt) { setenv("XDG_RUNTIME_DIR", saved_rt, 1); free(saved_rt); }
    else unsetenv("XDG_RUNTIME_DIR");
}

static void test_live_x11(struct xkb_context *ctx) {
    int scr_n = 0;
    xcb_connection_t *c1 = xcb_connect(NULL, &scr_n);
    xcb_connection_t *c2 = xcb_connect(NULL, NULL);
    assert(c1 && !xcb_connection_has_error(c1));
    assert(c2 && !xcb_connection_has_error(c2));
    const xcb_setup_t *setup = xcb_get_setup(c1);
    xcb_screen_iterator_t it = xcb_setup_roots_iterator(setup);
    for (int i = 0; i < scr_n; i++) xcb_screen_next(&it);
    xcb_window_t root = it.data->root;

    struct xkb_keymap *us = make_keymap(ctx, "us");
    SbHkXcbCtx x1 = { .conn = c1, .root = root }, x2 = { .conn = c2, .root = root };
    SbHkX11Ops o1 = sb_hk_xcb_ops(&x1), o2 = sb_hk_xcb_ops(&x2);
    SbHotkeyMgr m1 = { 0 }, m2 = { 0 };

    assert(sb_hk_x11_register(&m1, &o1, us, 100, 40, UI_MOD_CMD | UI_MOD_OPT | UI_MOD_SHIFT));
    // Second client must fail with real BadAccess and return false honestly.
    assert(!sb_hk_x11_register(&m2, &o2, us, 100, 40, UI_MOD_CMD | UI_MOD_OPT | UI_MOD_SHIFT));
    assert(sb_hk_x11_unregister(&m1, &o1, 100));
    free(xcb_get_input_focus_reply(c1, xcb_get_input_focus(c1), NULL));
    assert(sb_hk_x11_register(&m2, &o2, us, 100, 40, UI_MOD_CMD | UI_MOD_OPT | UI_MOD_SHIFT));
    sb_hk_x11_ungrab_all(&m2, &o2);

    xkb_keymap_unref(us);
    xcb_disconnect(c1);
    xcb_disconnect(c2);
    printf("hotkeys_linux_test: live X11 ok\n");
}

#ifdef SB_TEST_DBUS
typedef struct {
    pthread_mutex_t mu;
    pthread_cond_t  cv;
    bool            stop;
    bool            ready;
    int             bind_calls;
    int             close_calls;
    bool            saw_100;
    bool            saw_101;
    char            session[128];
    uint32_t        fired[16];
    size_t          n_fired;
} MockPortal;

static void mock_on_fire(void *ctx, uint32_t id) {
    MockPortal *mp = (MockPortal *)ctx;
    pthread_mutex_lock(&mp->mu);
    if (mp->n_fired < 16u) mp->fired[mp->n_fired++] = id;
    pthread_cond_broadcast(&mp->cv);
    pthread_mutex_unlock(&mp->mu);
}

static void emit_activated(DBusConnection *c, const char *session, const char *sid) {
    DBusMessage *sig = dbus_message_new_signal(SB_PORTAL_OBJ_PATH, SB_PORTAL_GS_IFACE, "Activated");
    assert(sig != NULL);
    DBusMessageIter it, dict;
    dbus_uint64_t ts = 42u;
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

static void *mock_portal_thread(void *arg) {
    MockPortal *mp = (MockPortal *)arg;
    DBusError err;
    dbus_error_init(&err);
    DBusConnection *c = dbus_bus_get_private(DBUS_BUS_SESSION, &err);
    assert(c && !dbus_error_is_set(&err));
    dbus_connection_set_exit_on_disconnect(c, FALSE);
    int r = dbus_bus_request_name(c, SB_PORTAL_BUS_NAME, DBUS_NAME_FLAG_REPLACE_EXISTING, &err);
    assert(r == DBUS_REQUEST_NAME_REPLY_PRIMARY_OWNER);

    pthread_mutex_lock(&mp->mu);
    mp->ready = true;
    pthread_cond_broadcast(&mp->cv);
    pthread_mutex_unlock(&mp->mu);

    int seq = 1;
    for (;;) {
        pthread_mutex_lock(&mp->mu);
        bool stop = mp->stop;
        pthread_mutex_unlock(&mp->mu);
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
                const char *id = NULL;
                DBusMessageIter args;
                assert(dbus_message_iter_init(m, &args));
                dbus_message_iter_get_basic(&args, &id);
                assert(strcmp(id, "org.tunaos.compass") == 0);
                DBusMessage *rep = dbus_message_new_method_return(m);
                dbus_connection_send(c, rep, NULL);
                dbus_message_unref(rep);
            } else if (dbus_message_is_method_call(m, SB_PORTAL_GS_IFACE, "CreateSession")) {
                char req_p[128], ses_p[128];
                snprintf(req_p, sizeof(req_p), "/org/freedesktop/portal/desktop/request/test/%d", seq);
                snprintf(ses_p, sizeof(ses_p), "/org/freedesktop/portal/desktop/session/test/%d", seq++);
                const char *rp = req_p, *sp = ses_p, *key = "session_handle";
                DBusMessage *rep = dbus_message_new_method_return(m);
                dbus_message_append_args(rep, DBUS_TYPE_OBJECT_PATH, &rp, DBUS_TYPE_INVALID);
                dbus_connection_send(c, rep, NULL);
                dbus_message_unref(rep);

                DBusMessage *sig = dbus_message_new_signal(req_p, SB_PORTAL_REQ_IFACE, "Response");
                DBusMessageIter it, dict, ent, var;
                dbus_uint32_t ok = 0u;
                dbus_message_iter_init_append(sig, &it);
                dbus_message_iter_append_basic(&it, DBUS_TYPE_UINT32, &ok);
                dbus_message_iter_open_container(&it, DBUS_TYPE_ARRAY, "{sv}", &dict);
                dbus_message_iter_open_container(&dict, DBUS_TYPE_DICT_ENTRY, NULL, &ent);
                dbus_message_iter_append_basic(&ent, DBUS_TYPE_STRING, &key);
                dbus_message_iter_open_container(&ent, DBUS_TYPE_VARIANT, "s", &var);
                dbus_message_iter_append_basic(&var, DBUS_TYPE_STRING, &sp);
                dbus_message_iter_close_container(&ent, &var);
                dbus_message_iter_close_container(&dict, &ent);
                dbus_message_iter_close_container(&it, &dict);
                dbus_connection_send(c, sig, NULL);
                dbus_message_unref(sig);
            } else if (dbus_message_is_method_call(m, SB_PORTAL_GS_IFACE, "BindShortcuts")) {
                DBusMessageIter it, arr, st, dict, ent, var;
                assert(dbus_message_iter_init(m, &it));
                const char *sp = NULL;
                dbus_message_iter_get_basic(&it, &sp);
                assert(dbus_message_iter_next(&it));
                dbus_message_iter_recurse(&it, &arr);
                bool s100 = false, s101 = false;
                while (dbus_message_iter_get_arg_type(&arr) == DBUS_TYPE_STRUCT) {
                    dbus_message_iter_recurse(&arr, &st);
                    const char *sid = NULL, *trig = NULL, *desc = NULL;
                    dbus_message_iter_get_basic(&st, &sid);
                    assert(dbus_message_iter_next(&st));
                    dbus_message_iter_recurse(&st, &dict);
                    while (dbus_message_iter_get_arg_type(&dict) == DBUS_TYPE_DICT_ENTRY) {
                        dbus_message_iter_recurse(&dict, &ent);
                        const char *k = NULL, *v = NULL;
                        dbus_message_iter_get_basic(&ent, &k);
                        dbus_message_iter_next(&ent);
                        dbus_message_iter_recurse(&ent, &var);
                        dbus_message_iter_get_basic(&var, &v);
                        if (strcmp(k, "preferred_trigger") == 0) trig = v;
                        if (strcmp(k, "description") == 0) desc = v;
                        dbus_message_iter_next(&dict);
                    }
                    assert(desc && desc[0] && trig && trig[0]);
                    if (strcmp(sid, "sb-100") == 0 && strcmp(trig, "CTRL+ALT+k") == 0) s100 = true;
                    if (strcmp(sid, "sb-101") == 0 && strcmp(trig, "LOGO+space") == 0) s101 = true;
                    dbus_message_iter_next(&arr);
                }
                const char *rp = "/org/freedesktop/portal/desktop/request/test/bind";
                DBusMessage *rep = dbus_message_new_method_return(m);
                dbus_message_append_args(rep, DBUS_TYPE_OBJECT_PATH, &rp, DBUS_TYPE_INVALID);
                dbus_connection_send(c, rep, NULL);
                dbus_message_unref(rep);

                pthread_mutex_lock(&mp->mu);
                mp->bind_calls++;
                mp->saw_100 = s100;
                mp->saw_101 = s101;
                snprintf(mp->session, sizeof(mp->session), "%s", sp);
                pthread_cond_broadcast(&mp->cv);
                pthread_mutex_unlock(&mp->mu);
            } else if (dbus_message_is_method_call(m, SB_PORTAL_SES_IFACE, "Close")) {
                pthread_mutex_lock(&mp->mu);
                mp->close_calls++;
                pthread_cond_broadcast(&mp->cv);
                pthread_mutex_unlock(&mp->mu);
            }
            dbus_connection_flush(c);
            dbus_message_unref(m);
        }
    }
    dbus_connection_close(c);
    dbus_connection_unref(c);
    return NULL;
}

static bool wait_until_ms(MockPortal *mp, int ms, bool (*pred)(const MockPortal *)) {
    struct timespec dl;
    clock_gettime(CLOCK_REALTIME, &dl);
    uint64_t ns = (uint64_t)dl.tv_nsec + (uint64_t)ms * 1000000uLL;
    dl.tv_sec += (time_t)(ns / 1000000000uLL);
    dl.tv_nsec = (long)(ns % 1000000000uLL);
    pthread_mutex_lock(&mp->mu);
    while (!pred(mp)) {
        if (pthread_cond_timedwait(&mp->cv, &mp->mu, &dl) == ETIMEDOUT) break;
    }
    bool ok = pred(mp);
    pthread_mutex_unlock(&mp->mu);
    return ok;
}

static bool pred_ready(const MockPortal *m) { return m->ready; }
static bool pred_bound(const MockPortal *m) { return m->bind_calls >= 1 && m->saw_100 && m->saw_101; }
static bool pred_fired1(const MockPortal *m) { return m->n_fired >= 1; }
static bool pred_fired2(const MockPortal *m) { return m->n_fired >= 2; }
static bool pred_closed(const MockPortal *m) { return m->close_calls >= 1; }

static void test_live_dbus(void) {
    dbus_threads_init_default();

    // 1. No portal on the private session bus -> register returns false honestly.
    SbHotkeyMgr no_portal = { 0 };
    assert(!sb_hk_portal_register(&no_portal, NULL, NULL, NULL, 100, 40, UI_MOD_CMD | UI_MOD_OPT));
    sb_hk_portal_destroy(no_portal.portal);

    // 2. Start mock GlobalShortcuts portal on the private session bus.
    MockPortal mp;
    memset(&mp, 0, sizeof(mp));
    pthread_mutex_init(&mp.mu, NULL);
    pthread_cond_init(&mp.cv, NULL);
    pthread_t th;
    assert(pthread_create(&th, NULL, mock_portal_thread, &mp) == 0);
    assert(wait_until_ms(&mp, 2000, pred_ready));

    SbHotkeyMgr mgr = { 0 };
    assert(sb_hk_portal_register(&mgr, NULL, mock_on_fire, &mp, 100, 40, UI_MOD_CMD | UI_MOD_OPT));
    assert(sb_hk_portal_register(&mgr, NULL, mock_on_fire, &mp, 101, 49, UI_MOD_CTRL));
    assert(wait_until_ms(&mp, 2000, pred_bound));
    assert(mp.bind_calls == 1); // Coalesced!

    DBusError err;
    dbus_error_init(&err);
    DBusConnection *sender = dbus_bus_get_private(DBUS_BUS_SESSION, &err);
    assert(sender && !dbus_error_is_set(&err));
    dbus_connection_set_exit_on_disconnect(sender, FALSE);

    // Wrong session is ignored; matching session fires 100.
    emit_activated(sender, "/org/freedesktop/portal/desktop/session/other/9", "sb-100");
    emit_activated(sender, mp.session, "sb-100");
    assert(wait_until_ms(&mp, 2000, pred_fired1));
    assert(mp.n_fired == 1 && mp.fired[0] == 100u);

    // Suppressed while recording, then fires 101 once resumed.
    sb_hk_portal_set_recording(&mgr, true);
    emit_activated(sender, mp.session, "sb-100");
    usleep(50000);
    sb_hk_portal_set_recording(&mgr, false);
    emit_activated(sender, mp.session, "sb-101");
    assert(wait_until_ms(&mp, 2000, pred_fired2));
    assert(mp.n_fired == 2 && mp.fired[1] == 101u);

    // Unregistering all shortcuts closes the portal session.
    assert(sb_hk_portal_unregister(&mgr, 100));
    assert(sb_hk_portal_unregister(&mgr, 101));
    assert(!sb_hk_portal_unregister(&mgr, 101));
    assert(wait_until_ms(&mp, 2000, pred_closed));

    sb_hk_portal_destroy(mgr.portal);
    dbus_connection_close(sender);
    dbus_connection_unref(sender);

    pthread_mutex_lock(&mp.mu);
    mp.stop = true;
    pthread_mutex_unlock(&mp.mu);
    pthread_join(th, NULL);
    pthread_cond_destroy(&mp.cv);
    pthread_mutex_destroy(&mp.mu);
    printf("hotkeys_linux_test: live D-Bus portal ok\n");
}
#endif

int main(int argc, char **argv) {
    struct xkb_context *ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    assert(ctx != NULL);

    bool run_x11 = false, run_dbus = false;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--x11") == 0) run_x11 = true;
        if (strcmp(argv[i], "--dbus") == 0) run_dbus = true;
    }

    test_keycode_mapping();
    test_modifier_mapping();
    test_xdg_triggers();
    test_xkb_push_keycode_and_recorder_mods(ctx);
    test_x11_grabs_and_regrab(ctx);
    test_x11_swap_regrab_and_same_client_conflict(ctx);
    test_portal_offline_and_parse();
    printf("hotkeys_linux_test: unit tests ok\n");

    if (run_x11) test_live_x11(ctx);
    if (run_dbus) {
#ifdef SB_TEST_DBUS
        test_live_dbus();
#else
        fprintf(stderr, "hotkeys_linux_test: rebuild with -DSB_TEST_DBUS for --dbus\n");
        xkb_context_unref(ctx);
        return 2;
#endif
    }

    xkb_context_unref(ctx);
    return 0;
}
