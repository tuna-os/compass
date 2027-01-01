#define _GNU_SOURCE
#include "shell_linux_internal.h"
#include "shell_linux_hotkeys.h"
#include "shell_linux_wayland.h"
#include "xdg-shell-client-protocol.h"
#include <errno.h>
#include <math.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <wayland-client.h>
#include <xkbcommon/xkbcommon.h>

static void wl_kbd_keymap(void *data, struct wl_keyboard *k, uint32_t fmt, int32_t fd, uint32_t size) {
    (void)k; LinuxShell *s = (LinuxShell *)data;
    if (fmt == WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1 && size > 0) {
        char *str = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
        if (str != MAP_FAILED) {
            if (s->xkb_st) { xkb_state_unref(s->xkb_st); s->xkb_st = NULL; }
            if (s->xkb_map) { xkb_keymap_unref(s->xkb_map); s->xkb_map = NULL; }
            s->xkb_map = xkb_keymap_new_from_string(s->xkb_ctx, str, XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
            if (s->xkb_map) s->xkb_st = xkb_state_new(s->xkb_map);
            sb_sh_xkb_compose_reset(s);
            munmap(str, size);
        }
    }
    close(fd);
}
static void wl_kbd_enter(void *d, struct wl_keyboard *k, uint32_t ser, struct wl_surface *sf, struct wl_array *ks) {
    (void)k;(void)ser;(void)ks;
    LinuxShell *s = (LinuxShell *)d;
    if (!sf || sf != s->wl_surf) return;
    sb_sh_focus_on_enter(&s->focus);
    sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_FOCUS, .t_ns = sb_sh_mono_ns() });
}
static void wl_kbd_leave(void *d, struct wl_keyboard *k, uint32_t ser, struct wl_surface *sf) {
    (void)k;(void)ser;
    LinuxShell *s = (LinuxShell *)d;
    // libwayland delivers sf == NULL for an in-flight leave of an already-destroyed surface.
    if (!sf || sf != s->wl_surf) return;
    sb_sh_wl_repeat_stop(&s->wl_rep);
    sb_sh_xkb_compose_reset(s); sb_sh_wl_clip_on_blur(s);
    sb_sh_focus_on_leave(&s->focus, sb_sh_mono_ns(), s->daemon_mode, s->visible, s->shown_at_ns);
}
static void wl_kbd_key(void *data, struct wl_keyboard *k, uint32_t ser, uint32_t t, uint32_t key, uint32_t state) {
    (void)k;(void)ser;(void)t;
    LinuxShell *s = (LinuxShell *)data;
    uint32_t kc = key + 8u;
    if (state == WL_KEYBOARD_KEY_STATE_PRESSED) {
        sb_sh_push_xkb_key(s, kc, 0, false, false);
        bool repeats = s->xkb_map && xkb_keymap_key_repeats(s->xkb_map, kc);
        sb_sh_wl_repeat_press(&s->wl_rep, kc, repeats, sb_sh_mono_ns());
    } else if (state == WL_KEYBOARD_KEY_STATE_RELEASED) {
        sb_sh_wl_repeat_release(&s->wl_rep, kc);
    }
}
static void wl_kbd_mods(void *data, struct wl_keyboard *k, uint32_t ser, uint32_t dep, uint32_t lat, uint32_t lock, uint32_t grp) {
    (void)k;(void)ser; LinuxShell *s = (LinuxShell *)data;
    if (s->xkb_st) xkb_state_update_mask(s->xkb_st, dep, lat, lock, 0, 0, grp);
}
static void wl_kbd_repeat(void *d, struct wl_keyboard *k, int32_t rate, int32_t delay) {
    (void)k;
    sb_sh_wl_repeat_set_info(&((LinuxShell *)d)->wl_rep, rate, delay);
}
static const struct wl_keyboard_listener kbd_l = {
    .keymap = wl_kbd_keymap, .enter = wl_kbd_enter, .leave = wl_kbd_leave,
    .key = wl_kbd_key, .modifiers = wl_kbd_mods, .repeat_info = wl_kbd_repeat,
};

static void wl_ptr_enter(void *d, struct wl_pointer *p, uint32_t s, struct wl_surface *sf, wl_fixed_t x, wl_fixed_t y) {
    LinuxShell *sh = (LinuxShell *)d; if (sf) sb_sh_wl_cursor_set_default(sh, p, s);
    sh->wl_ptr_surf = sf;
    if (sf != sh->wl_surf) return;
    sh->ptr_x = wl_fixed_to_double(x); sh->ptr_y = wl_fixed_to_double(y);
    double inv_ui = (sh->ui_scale > 0.0f) ? (1.0 / (double)sh->ui_scale) : 1.0;
    sb_sh_push_ev(sh, (HostEvent){ .kind = GUI2_EV_MOVE, .a = (int32_t)lround(sh->ptr_x * inv_ui * 16.0), .b = (int32_t)lround(sh->ptr_y * inv_ui * 16.0), .t_ns = sb_sh_mono_ns() });
}
static void wl_ptr_leave(void *d, struct wl_pointer *p, uint32_t s, struct wl_surface *sf) {
    (void)p;(void)s; LinuxShell *sh = (LinuxShell *)d;
    if (sh->wl_ptr_surf == sf) sh->wl_ptr_surf = NULL;
    sb_sh_wl_scroll_reset(&sh->wl_scroll);
    if (sf && sf == sh->wl_surf) {
        if (!sh->wl_ptr_down) sb_sh_push_ev(sh, (HostEvent){ .kind = GUI2_EV_MOVE, .a = -16, .b = -16, .t_ns = sb_sh_mono_ns() });
        sh->wl_ptr_down = false;
    }
}
static void wl_ptr_motion(void *d, struct wl_pointer *p, uint32_t t, wl_fixed_t x, wl_fixed_t y) {
    (void)p;(void)t; LinuxShell *sh = (LinuxShell *)d;
    if (sh->wl_ptr_surf != sh->wl_surf) return;
    sh->ptr_x = wl_fixed_to_double(x); sh->ptr_y = wl_fixed_to_double(y);
    double inv_ui = (sh->ui_scale > 0.0f) ? (1.0 / (double)sh->ui_scale) : 1.0;
    sb_sh_push_ev(sh, (HostEvent){ .kind = GUI2_EV_MOVE, .a = (int32_t)lround(sh->ptr_x * inv_ui * 16.0), .b = (int32_t)lround(sh->ptr_y * inv_ui * 16.0), .t_ns = sb_sh_mono_ns() });
}
static void wl_ptr_btn(void *d, struct wl_pointer *p, uint32_t s, uint32_t t, uint32_t btn, uint32_t st) {
    (void)p;(void)s;(void)t; LinuxShell *sh = (LinuxShell *)d;
    if (sb_sh_wl_is_backdrop_surface(sh, sh->wl_ptr_surf)) {
        if (st == WL_POINTER_BUTTON_STATE_PRESSED && sh->daemon_mode && sh->visible) {
            sb_sh_push_ev(sh, (HostEvent){ .kind = GUI2_EV_BLUR, .t_ns = sb_sh_mono_ns() });
        }
        return;
    }
    if (sh->wl_ptr_surf != sh->wl_surf) return;
    uint32_t mods = sb_sh_normalize_mods(sb_sh_xkb_mods(sh->xkb_st));
    double inv_ui = (sh->ui_scale > 0.0f) ? (1.0 / (double)sh->ui_scale) : 1.0;
    if (btn == 272u || (btn == 273u && st == WL_POINTER_BUTTON_STATE_PRESSED)) {
        if (btn == 272u) sh->wl_ptr_down = (st == WL_POINTER_BUTTON_STATE_PRESSED);
        sb_sh_push_ev(sh, (HostEvent){ .kind = (btn == 273u || sh->wl_ptr_down ? GUI2_EV_DOWN : GUI2_EV_UP),
                                       .mods = mods | (btn == 273u ? UI_MOD_RIGHT_BUTTON : 0u), .a = (int32_t)lround(sh->ptr_x * inv_ui * 16.0), .b = (int32_t)lround(sh->ptr_y * inv_ui * 16.0), .t_ns = sb_sh_mono_ns() });
    }
}
static void wl_ptr_flush_scroll(LinuxShell *sh) {
    int32_t dx16 = 0, dy16 = 0;
    if (!sb_sh_wl_scroll_take(&sh->wl_scroll, &dx16, &dy16)) return;
    if (sh->wl_ptr_surf != sh->wl_surf) return;
    uint32_t mods = sb_sh_normalize_mods(sb_sh_xkb_mods(sh->xkb_st));
    sb_sh_push_ev(sh, (HostEvent){ .kind = GUI2_EV_SCROLL, .mods = mods, .a = dx16, .b = dy16, .t_ns = sb_sh_mono_ns() });
}
static void wl_ptr_axis(void *d, struct wl_pointer *p, uint32_t t, uint32_t ax, wl_fixed_t v) {
    (void)t; LinuxShell *sh = (LinuxShell *)d;
    sb_sh_wl_scroll_axis(&sh->wl_scroll, ax, wl_fixed_to_double(v));
    if (p && wl_pointer_get_version(p) < WL_POINTER_FRAME_SINCE_VERSION) wl_ptr_flush_scroll(sh);
}
static void wl_ptr_frame(void *d, struct wl_pointer *p) { (void)p; wl_ptr_flush_scroll((LinuxShell *)d); }
static void wl_ptr_src(void *d, struct wl_pointer *p, uint32_t s) { (void)p; sb_sh_wl_scroll_source(&((LinuxShell *)d)->wl_scroll, s); }
static void wl_ptr_stop(void *d, struct wl_pointer *p, uint32_t t, uint32_t a) { (void)d;(void)p;(void)t;(void)a; }
static void wl_ptr_disc(void *d, struct wl_pointer *p, uint32_t a, int32_t v) { (void)p; sb_sh_wl_scroll_discrete(&((LinuxShell *)d)->wl_scroll, a, v); }
#ifdef WL_POINTER_AXIS_VALUE120_SINCE_VERSION
static void wl_ptr_val120(void *d, struct wl_pointer *p, uint32_t a, int32_t v) { (void)p; sb_sh_wl_scroll_value120(&((LinuxShell *)d)->wl_scroll, a, v); }
#endif
static const struct wl_pointer_listener ptr_l = {
    .enter = wl_ptr_enter, .leave = wl_ptr_leave, .motion = wl_ptr_motion, .button = wl_ptr_btn,
    .axis = wl_ptr_axis, .frame = wl_ptr_frame, .axis_source = wl_ptr_src, .axis_stop = wl_ptr_stop, .axis_discrete = wl_ptr_disc,
#ifdef WL_POINTER_AXIS_VALUE120_SINCE_VERSION
    .axis_value120 = wl_ptr_val120,
#endif
};

static void wl_seat_caps(void *d, struct wl_seat *st, uint32_t caps) {
    LinuxShell *s = (LinuxShell *)d;
    if ((caps & WL_SEAT_CAPABILITY_KEYBOARD) && !s->wl_kbd) {
        s->wl_kbd = wl_seat_get_keyboard(st);
        wl_keyboard_add_listener(s->wl_kbd, &kbd_l, s);
    } else if (!(caps & WL_SEAT_CAPABILITY_KEYBOARD) && s->wl_kbd) {
        sb_sh_wl_repeat_stop(&s->wl_rep);
        if (wl_keyboard_get_version(s->wl_kbd) >= WL_KEYBOARD_RELEASE_SINCE_VERSION) wl_keyboard_release(s->wl_kbd);
        else wl_keyboard_destroy(s->wl_kbd);
        s->wl_kbd = NULL;
    }
    if ((caps & WL_SEAT_CAPABILITY_POINTER) && !s->wl_ptr) {
        s->wl_ptr = wl_seat_get_pointer(st);
        wl_pointer_add_listener(s->wl_ptr, &ptr_l, s);
    } else if (!(caps & WL_SEAT_CAPABILITY_POINTER) && s->wl_ptr) {
        sb_sh_wl_cursor_release_ptr(s);
        if (wl_pointer_get_version(s->wl_ptr) >= WL_POINTER_RELEASE_SINCE_VERSION) wl_pointer_release(s->wl_ptr);
        else wl_pointer_destroy(s->wl_ptr);
        s->wl_ptr = NULL;
    }
}
static void wl_seat_name(void *d, struct wl_seat *st, const char *n) { (void)d;(void)st;(void)n; }
static const struct wl_seat_listener seat_l = { .capabilities = wl_seat_caps, .name = wl_seat_name };

static void xdg_ping(void *d, struct xdg_wm_base *b, uint32_t ser) { (void)d; xdg_wm_base_pong(b, ser); }
static const struct xdg_wm_base_listener xdg_base_l = { .ping = xdg_ping };
static void xdg_surf_cfg(void *d, struct xdg_surface *xs, uint32_t ser) {
    LinuxShell *s = (LinuxShell *)d;
    xdg_surface_ack_configure(xs, ser);
    s->configured = true;
}
static const struct xdg_surface_listener xdg_surf_l = { .configure = xdg_surf_cfg };
static void xdg_top_cfg(void *d, struct xdg_toplevel *xt, int32_t w, int32_t h, struct wl_array *st) {
    // The launcher owns its fixed logical size (min == max, matching sb_sh_wl_layer_cfg);
    // ignore stale or intermediate configure echoes so they never clobber w_pt/h_pt.
    (void)d; (void)xt; (void)w; (void)h; (void)st;
}
static void xdg_set_fixed_bounds(LinuxShell *s, int32_t lw, int32_t lh) {
    SbWlBoundsOrder ord = sb_sh_xdg_bounds_order(s->wl_bounds_w, s->wl_bounds_h, lw, lh);
    if (ord == SB_WL_BOUNDS_MAX_FIRST) {
        xdg_toplevel_set_max_size(s->xdg_top, lw, lh);
        xdg_toplevel_set_min_size(s->xdg_top, lw, lh);
    } else {
        xdg_toplevel_set_min_size(s->xdg_top, ord == SB_WL_BOUNDS_RELAX_MIN ? 0 : lw,
                                  ord == SB_WL_BOUNDS_RELAX_MIN ? 0 : lh);
        xdg_toplevel_set_max_size(s->xdg_top, lw, lh);
        if (ord == SB_WL_BOUNDS_RELAX_MIN) xdg_toplevel_set_min_size(s->xdg_top, lw, lh);
    }
    s->wl_bounds_w = lw; s->wl_bounds_h = lh;
}
static void xdg_top_close(void *d, struct xdg_toplevel *xt) {
    (void)xt; LinuxShell *s = (LinuxShell *)d;
    if (s->daemon_mode) {
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_BLUR, .t_ns = sb_sh_mono_ns() });
    } else {
        s->closed = true;
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_QUIT, .t_ns = sb_sh_mono_ns() });
    }
}
static const struct xdg_toplevel_listener xdg_top_l = { .configure = xdg_top_cfg, .close = xdg_top_close };

static void reg_global(void *d, struct wl_registry *reg, uint32_t name, const char *iface, uint32_t ver) {
    LinuxShell *s = (LinuxShell *)d;
    if (strcmp(iface, wl_compositor_interface.name) == 0) s->wl_comp = wl_registry_bind(reg, name, &wl_compositor_interface, ver < 4 ? ver : 4);
    else if (strcmp(iface, xdg_wm_base_interface.name) == 0) { s->xdg_base = wl_registry_bind(reg, name, &xdg_wm_base_interface, ver < 2 ? ver : 2); xdg_wm_base_add_listener(s->xdg_base, &xdg_base_l, s); }
#ifdef WL_POINTER_AXIS_VALUE120_SINCE_VERSION
    else if (strcmp(iface, wl_seat_interface.name) == 0) { s->wl_seat = wl_registry_bind(reg, name, &wl_seat_interface, ver < 8 ? ver : 8); wl_seat_add_listener(s->wl_seat, &seat_l, s); sb_sh_wl_ime_maybe_create(s); sb_sh_wl_clip_maybe_create(s); }
#else
    else if (strcmp(iface, wl_seat_interface.name) == 0) { s->wl_seat = wl_registry_bind(reg, name, &wl_seat_interface, ver < 5 ? ver : 5); wl_seat_add_listener(s->wl_seat, &seat_l, s); sb_sh_wl_ime_maybe_create(s); sb_sh_wl_clip_maybe_create(s); }
#endif
    else if (strcmp(iface, wl_output_interface.name) == 0) sb_sh_wl_output_add(s, reg, name, ver);
    else sb_sh_wl_bind_ext_global(s, reg, name, iface, ver);
}
static void reg_rem(void *d, struct wl_registry *r, uint32_t n) { (void)r; sb_sh_wl_output_remove((LinuxShell *)d, n); }
static const struct wl_registry_listener reg_l = { .global = reg_global, .global_remove = reg_rem };

static void wayland_destroy_window(LinuxShell *s) {
    sb_sh_wl_repeat_stop(&s->wl_rep);
    sb_sh_focus_reset(&s->focus);
    sb_sh_wl_scroll_reset(&s->wl_scroll);
    sb_sh_wl_ime_on_hide(s); sb_sh_wl_backdrop_destroy(s); // before GPU teardown can unmap wl_surf
    if (s->gpu) gui2_linux_gpu_rebind_surface(s->gpu, NULL, s->w_pt, s->h_pt, s->scale);
    if (s->xdg_top) { xdg_toplevel_destroy(s->xdg_top); s->xdg_top = NULL; }
    s->wl_bounds_w = 0; s->wl_bounds_h = 0;
    if (s->xdg_surf) { xdg_surface_destroy(s->xdg_surf); s->xdg_surf = NULL; }
    sb_sh_wl_destroy_surface_exts(s);
    if (s->wl_surf) { wl_surface_destroy(s->wl_surf); s->wl_surf = NULL; }
    if (s->wl_dpy) wl_display_flush(s->wl_dpy);
}

static bool wayland_wait_configured(LinuxShell *s, int timeout_ms) {
    uint64_t deadline_ns = sb_sh_mono_ns() + (uint64_t)timeout_ms * 1000000uLL;
    while (!sb_sh_wl_ready(s)) {
        if (wl_display_dispatch_pending(s->wl_dpy) < 0) return false;
        if (sb_sh_wl_ready(s)) return true;
        int spins = 0;
        while (wl_display_prepare_read(s->wl_dpy) != 0) {
            if (wl_display_dispatch_pending(s->wl_dpy) < 0 || ++spins >= 32) return false;
        }
        if (sb_sh_wl_ready(s)) {
            wl_display_cancel_read(s->wl_dpy);
            return true;
        }
        if (wl_display_flush(s->wl_dpy) < 0 && errno != EAGAIN) {
            wl_display_cancel_read(s->wl_dpy);
            return false;
        }
        uint64_t now = sb_sh_mono_ns();
        if (now >= deadline_ns) {
            wl_display_cancel_read(s->wl_dpy);
            break;
        }
        int rem_ms = (int)((deadline_ns - now + 999999uLL) / 1000000uLL);
        struct pollfd pfd = { .fd = wl_display_get_fd(s->wl_dpy), .events = POLLIN };
        int pr = poll(&pfd, 1, rem_ms);
        if (pr > 0 && (pfd.revents & POLLIN)) {
            if (wl_display_read_events(s->wl_dpy) < 0 || wl_display_dispatch_pending(s->wl_dpy) < 0) return false;
        } else {
            wl_display_cancel_read(s->wl_dpy);
            if (pr < 0 && errno == EINTR) continue;
            if (pr > 0 && (pfd.revents & (POLLERR | POLLHUP | POLLNVAL))) return false;
            break;
        }
    }
    return sb_sh_wl_finish_wait(s);
}

static bool wayland_create_window(LinuxShell *s, bool want_backdrop) {
    if (s->wl_surf) return true;
    bool use_layer = sb_sh_wl_wants_layer_shell(s);
    if (!s->wl_dpy || !s->wl_comp || (!use_layer && !s->xdg_base)) return false;
    s->configured = false;
    s->wl_surf = wl_compositor_create_surface(s->wl_comp);
    if (!s->wl_surf) return false;
    int32_t lw = 0, lh = 0;
    sb_sh_wl_setup_surface_scale(s, &lw, &lh);
    if (use_layer) {
        if (!sb_sh_wl_attach_layer_role(s, lw, lh, want_backdrop)) { wayland_destroy_window(s); return false; }
    } else {
        s->xdg_surf = xdg_wm_base_get_xdg_surface(s->xdg_base, s->wl_surf);
        if (!s->xdg_surf) { wayland_destroy_window(s); return false; }
        xdg_surface_add_listener(s->xdg_surf, &xdg_surf_l, s);
        s->xdg_top = xdg_surface_get_toplevel(s->xdg_surf);
        if (!s->xdg_top) { wayland_destroy_window(s); return false; }
        xdg_toplevel_add_listener(s->xdg_top, &xdg_top_l, s);
        xdg_toplevel_set_title(s->xdg_top, "Compass");
        xdg_toplevel_set_app_id(s->xdg_top, "org.tunaos.compass");
        xdg_set_fixed_bounds(s, lw, lh);
    }
    wl_surface_commit(s->wl_surf);
    if (!wayland_wait_configured(s, 1000)) {
        wayland_destroy_window(s);
        return false;
    }
    return true;
}

static void wayland_cleanup(LinuxShell *s) {
    sb_sh_wl_repeat_stop(&s->wl_rep);
    sb_sh_focus_reset(&s->focus);
    sb_sh_wl_ime_on_hide(s);
    if (s->xdg_top) { xdg_toplevel_destroy(s->xdg_top); s->xdg_top = NULL; }
    s->wl_bounds_w = 0; s->wl_bounds_h = 0;
    if (s->xdg_surf) { xdg_surface_destroy(s->xdg_surf); s->xdg_surf = NULL; }
    sb_sh_wl_destroy_surface_exts(s);
    if (s->wl_surf) { wl_surface_destroy(s->wl_surf); s->wl_surf = NULL; }
    if (s->wl_kbd) { wl_keyboard_destroy(s->wl_kbd); s->wl_kbd = NULL; }
    sb_sh_wl_cursor_release_ptr(s);
    if (s->wl_ptr) { wl_pointer_destroy(s->wl_ptr); s->wl_ptr = NULL; }
    sb_sh_wl_ime_destroy(s); sb_sh_wl_clip_destroy(s);
    if (s->wl_seat) { wl_seat_destroy(s->wl_seat); s->wl_seat = NULL; }
    sb_sh_wl_outputs_destroy(s);
    sb_sh_wl_destroy_ext_globals(s);
    if (s->xdg_base) { xdg_wm_base_destroy(s->xdg_base); s->xdg_base = NULL; }
    if (s->wl_comp) { wl_compositor_destroy(s->wl_comp); s->wl_comp = NULL; }
    if (s->wl_reg) { wl_registry_destroy(s->wl_reg); s->wl_reg = NULL; }
    if (s->wl_dpy) { wl_display_disconnect(s->wl_dpy); s->wl_dpy = NULL; }
    sb_sh_xkb_cleanup(s);
}

static void xcb_cleanup(LinuxShell *s) {
    sb_sh_focus_reset(&s->focus);
    s->xcb_rep.detectable = false;
    sb_sh_xcb_repeat_reset(&s->xcb_rep);
    s->xcb_hk_rep.detectable = false;
    sb_sh_xcb_hk_reset(&s->xcb_hk_rep, &s->xcb_hk_grab_kc);
    if (s->xcb_cmap && s->xcb_conn) { xcb_free_colormap(s->xcb_conn, s->xcb_cmap); s->xcb_cmap = 0; }
    if (s->xcb_conn) { xcb_disconnect(s->xcb_conn); s->xcb_conn = NULL; }
    s->xcb_win = 0;
    s->xcb_xkb_event_base = 0u;
    s->xcb_xkb_group = 0u;
    s->xcb_kde_blur = XCB_ATOM_NONE;
    s->xcb_xkb_rules_atom = XCB_ATOM_NONE;
    s->xcb_xkb_rules_len = UINT16_MAX;
    sb_sh_xkb_cleanup(s);
}

void sb_sh_display_cleanup(LinuxShell *s) {
    wayland_cleanup(s);
    xcb_cleanup(s);
}

bool sb_sh_try_wayland(LinuxShell *s) {
    s->wl_dpy = wl_display_connect(NULL);
    if (!s->wl_dpy) return false;
    s->wl_out_scale = 1;
    sb_sh_wl_repeat_init(&s->wl_rep);
    s->xkb_ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    sb_sh_xkb_compose_init(s);
    s->wl_reg = wl_display_get_registry(s->wl_dpy);
    wl_registry_add_listener(s->wl_reg, &reg_l, s);
    if (wl_display_roundtrip(s->wl_dpy) < 0 || wl_display_roundtrip(s->wl_dpy) < 0 ||
        !s->wl_comp || (!s->xdg_base && !sb_sh_wl_wants_layer_shell(s))) {
        wayland_cleanup(s);
        return false;
    }

    bool start_vis = !(s->start_hidden && s->daemon_mode);
    if (!wayland_create_window(s, start_vis)) {
        wayland_cleanup(s);
        return false;
    }
    uint32_t bs = sb_sh_wl_buffer_scale(s);
    Gui2LinuxSurfaceDesc sd = { .kind = GUI2_LINUX_SURFACE_WAYLAND, .display_or_conn = s->wl_dpy, .wl_surface = s->wl_surf, .buffer_scale = bs };
    s->gpu = gui2_linux_gpu_create(&sd, s->w_pt, s->h_pt, s->scale, s->light_mode);
    if (!s->gpu) {
        wayland_cleanup(s);
        return false;
    }
    s->kind = GUI2_LINUX_SURFACE_WAYLAND;
    if (s->start_hidden && s->daemon_mode) {
        wayland_destroy_window(s);
        s->visible = false;
    } else {
        s->visible = true;
        s->shown_at_ns = sb_sh_mono_ns();
    }
    return true;
}

static xcb_atom_t xcb_intern(xcb_connection_t *c, const char *name) {
    xcb_intern_atom_cookie_t ck = xcb_intern_atom(c, 0, (uint16_t)strlen(name), name);
    xcb_intern_atom_reply_t *r = xcb_intern_atom_reply(c, ck, NULL);
    xcb_atom_t a = r ? r->atom : XCB_ATOM_NONE;
    free(r);
    return a;
}

static xcb_visualid_t find_xcb_argb32_visual(xcb_screen_t *scr) {
    xcb_depth_iterator_t di = xcb_screen_allowed_depths_iterator(scr);
    for (; di.rem; xcb_depth_next(&di)) {
        if (di.data->depth != 32) continue;
        xcb_visualtype_iterator_t vi = xcb_depth_visuals_iterator(di.data);
        for (; vi.rem; xcb_visualtype_next(&vi)) {
            if (vi.data->_class == XCB_VISUAL_CLASS_TRUE_COLOR) return vi.data->visual_id;
        }
    }
    return 0;
}

static void xcb_recenter_window(LinuxShell *s) {
    uint16_t pw = (uint16_t)lroundf((float)s->w_pt * s->scale);
    uint16_t ph = (uint16_t)lroundf((float)s->h_pt * s->scale);
    int16_t cx = 0, cy = 0;
    sb_sh_xcb_compute_panel_pos(s->xcb_conn, s->xcb_root, s->xcb_win, s->xcb_net_active, pw, ph, 0, 0, &cx, &cy);
    if (pw >= 16u && ph >= 16u) sb_sh_xcb_set_normal_hints(s->xcb_conn, s->xcb_win, cx, cy, pw, ph, true);
    uint32_t pos[2] = { (uint32_t)(int32_t)cx, (uint32_t)(int32_t)cy };
    xcb_configure_window(s->xcb_conn, s->xcb_win, XCB_CONFIG_WINDOW_X | XCB_CONFIG_WINDOW_Y, pos);
}

static bool xcb_refresh_scale(LinuxShell *s) {
    float next_base = sb_sh_x11_detect_scale(s->xcb_conn, s->xcb_root, getenv("SWITCHBLADE_SCALE"));
    if (fabsf(next_base - s->base_scale) < 0.01f) return false;
    s->base_scale = next_base;
    s->scale = s->base_scale * (s->ui_scale > 0.0f ? s->ui_scale : 1.0f);
    sb_sh_display_apply_size(s, true, false);
    if (s->gpu && (s->headless || s->visible)) gui2_linux_gpu_resize(s->gpu, s->w_pt, s->h_pt, s->scale);
    if (s->visible) {
        uint64_t now = sb_sh_mono_ns();
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_RESIZE, .a = (int32_t)(s->w_pt * 16u), .b = (int32_t)(s->h_pt * 16u), .t_ns = now });
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_TICK, .a = GUI2_TICK_ANIMATION, .t_ns = now });
    }
    return true;
}

bool sb_sh_try_xcb(LinuxShell *s) {
    int scr_num = 0;
    s->xcb_conn = xcb_connect(NULL, &scr_num);
    if (!s->xcb_conn || xcb_connection_has_error(s->xcb_conn)) {
        if (s->xcb_conn) { xcb_disconnect(s->xcb_conn); s->xcb_conn = NULL; }
        return false;
    }

    const xcb_setup_t *setup = xcb_get_setup(s->xcb_conn);
    xcb_screen_iterator_t it = xcb_setup_roots_iterator(setup);
    for (int i = 0; i < scr_num; i++) xcb_screen_next(&it);
    xcb_screen_t *scr = it.data;
    s->xcb_root = scr->root;
    s->base_scale = sb_sh_x11_detect_scale(s->xcb_conn, s->xcb_root, getenv("SWITCHBLADE_SCALE"));
    s->scale = s->base_scale * (s->ui_scale > 0.0f ? s->ui_scale : 1.0f);

    // Initialize XKB, Compose, and the X11 XKB extension (group bits + live layout reload)
    // without adding any shared-library dependency beyond libxcb and libxkbcommon.
    s->xkb_ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    sb_sh_xkb_compose_init(s);
    sb_sh_xcb_xkb_init(s);

    s->xcb_net_active = xcb_intern(s->xcb_conn, "_NET_ACTIVE_WINDOW");
    s->xcb_randr_event_base = os_lin_x11_randr_select_screen_change(s->xcb_conn, s->xcb_root);

    uint16_t pw = (uint16_t)roundf((float)s->w_pt * s->scale);
    uint16_t ph = (uint16_t)roundf((float)s->h_pt * s->scale);
    int16_t cx = 0, cy = 0;
    sb_sh_xcb_compute_panel_pos(s->xcb_conn, s->xcb_root, s->xcb_win, s->xcb_net_active,
                                pw, ph, scr->width_in_pixels, scr->height_in_pixels, &cx, &cy);

    // Prefer 32-bit ARGB TrueColor visual for true transparent rounded squircle corners on X11 compositors
    xcb_visualid_t argb_vis = find_xcb_argb32_visual(scr);
    uint8_t depth = XCB_COPY_FROM_PARENT;
    xcb_visualid_t visual = scr->root_visual;
    uint32_t mask = XCB_CW_BACK_PIXEL | XCB_CW_EVENT_MASK;
    uint32_t vals[4];
    uint32_t ev_mask = SB_SH_XCB_WIN_EVENT_MASK;

    if (argb_vis != 0) {
        depth = 32;
        visual = argb_vis;
        s->xcb_cmap = xcb_generate_id(s->xcb_conn);
        xcb_create_colormap(s->xcb_conn, XCB_COLORMAP_ALLOC_NONE, s->xcb_cmap, scr->root, visual);
        mask = XCB_CW_BACK_PIXEL | XCB_CW_BORDER_PIXEL | XCB_CW_EVENT_MASK | XCB_CW_COLORMAP;
        vals[0] = 0;
        vals[1] = 0;
        vals[2] = ev_mask;
        vals[3] = s->xcb_cmap;
    } else {
        vals[0] = scr->black_pixel;
        vals[1] = ev_mask;
    }

    s->xcb_win = xcb_generate_id(s->xcb_conn);
    xcb_create_window(s->xcb_conn, depth, s->xcb_win, scr->root,
                      cx, cy, pw, ph, 0, XCB_WINDOW_CLASS_INPUT_OUTPUT, visual, mask, vals);
    xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, XCB_ATOM_WM_NAME,
                        XCB_ATOM_STRING, 8, 7, "Compass");
    static const char wm_class[] = "compass\0org.tunaos.compass\0";
    xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, XCB_ATOM_WM_CLASS,
                        XCB_ATOM_STRING, 8, (uint32_t)(sizeof(wm_class) - 1u), wm_class);
    xcb_atom_t net_wm_name = xcb_intern(s->xcb_conn, "_NET_WM_NAME");
    xcb_atom_t utf8_string = xcb_intern(s->xcb_conn, "UTF8_STRING");
    if (net_wm_name != XCB_ATOM_NONE && utf8_string != XCB_ATOM_NONE) {
        xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, net_wm_name,
                            utf8_string, 8, 7, "Compass");
    }
    // EWMH §5.13 pairs _NET_WM_PID with WM_CLIENT_MACHINE (no trailing NUL) so
    // X11 window discovery tools (Haunt, xdotool) can identify the process.
    char client_host[256];
    if (gethostname(client_host, sizeof(client_host) - 1u) == 0) {
        client_host[sizeof(client_host) - 1u] = '\0';
        size_t client_host_len = strlen(client_host);
        if (client_host_len > 0u) {
            xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win,
                                XCB_ATOM_WM_CLIENT_MACHINE, XCB_ATOM_STRING, 8,
                                (uint32_t)client_host_len, client_host);
            xcb_atom_t net_wm_pid = xcb_intern(s->xcb_conn, "_NET_WM_PID");
            if (net_wm_pid != XCB_ATOM_NONE) {
                uint32_t pid = (uint32_t)getpid();
                xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, net_wm_pid,
                                    XCB_ATOM_CARDINAL, 32, 1, &pid);
            }
        }
    }

    // Borderless floating dialog + KDE blur-behind hint
    uint32_t motif_hints[5] = { 2u, 0u, 0u, 0u, 0u }; // MWM_HINTS_DECORATIONS = 2, decorations = 0
    xcb_atom_t motif = xcb_intern(s->xcb_conn, "_MOTIF_WM_HINTS");
    xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, motif, motif, 32, 5, motif_hints);

    xcb_atom_t wt = xcb_intern(s->xcb_conn, "_NET_WM_WINDOW_TYPE");
    xcb_atom_t wtd = xcb_intern(s->xcb_conn, "_NET_WM_WINDOW_TYPE_DIALOG");
    xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, wt, XCB_ATOM_ATOM, 32, 1, &wtd);

    xcb_atom_t ws = xcb_intern(s->xcb_conn, "_NET_WM_STATE");
    xcb_atom_t states[2] = {
        xcb_intern(s->xcb_conn, "_NET_WM_STATE_ABOVE"),
        xcb_intern(s->xcb_conn, "_NET_WM_STATE_SKIP_TASKBAR"),
    };
    xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, ws, XCB_ATOM_ATOM, 32, 2, states);

    s->xcb_kde_blur = xcb_intern(s->xcb_conn, "_KDE_NET_WM_BLUR_BEHIND_REGION");
    uint32_t blur_rect[4] = { 0, 0, pw, ph };
    if (s->xcb_kde_blur != XCB_ATOM_NONE) {
        xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, s->xcb_kde_blur, XCB_ATOM_CARDINAL, 32, 4, blur_rect);
    }

    sb_sh_xcb_set_normal_hints(s->xcb_conn, s->xcb_win, cx, cy, pw, ph, true);
    s->xcb_wm_protocols = xcb_intern(s->xcb_conn, "WM_PROTOCOLS");
    s->xcb_wm_delete = xcb_intern(s->xcb_conn, "WM_DELETE_WINDOW");
    xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win, s->xcb_wm_protocols, XCB_ATOM_ATOM, 32, 1, &s->xcb_wm_delete);

    if (!(s->start_hidden && s->daemon_mode)) {
        xcb_map_window(s->xcb_conn, s->xcb_win);
        s->visible = true;
        s->shown_at_ns = sb_sh_mono_ns();
    }
    xcb_flush(s->xcb_conn);

    Gui2LinuxSurfaceDesc sd = { .kind = GUI2_LINUX_SURFACE_XCB, .display_or_conn = s->xcb_conn, .xcb_window = s->xcb_win };
    s->gpu = gui2_linux_gpu_create(&sd, s->w_pt, s->h_pt, s->scale, s->light_mode);
    if (!s->gpu) {
        xcb_cleanup(s);
        return false;
    }
    s->kind = GUI2_LINUX_SURFACE_XCB;
    return true;
}

static void pump_xcb_events(LinuxShell *s) {
    xcb_generic_event_t *ev = NULL;
    while ((ev = xcb_poll_for_event(s->xcb_conn)) != NULL) {
        uint8_t rt = ev->response_type & ~0x80u;
        if (rt == XCB_CLIENT_MESSAGE) {
            xcb_client_message_event_t *cm = (xcb_client_message_event_t *)ev;
            if (cm->data.data32[0] == s->xcb_wm_delete) {
                if (s->daemon_mode) sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_BLUR, .t_ns = sb_sh_mono_ns() });
                else sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_QUIT, .t_ns = sb_sh_mono_ns() });
            }
        } else if (rt == XCB_MAP_NOTIFY) {
            if (s->visible) {
                xcb_set_input_focus(s->xcb_conn, XCB_INPUT_FOCUS_POINTER_ROOT, s->xcb_win, XCB_CURRENT_TIME);
                xcb_flush(s->xcb_conn);
            }
        } else if (rt == XCB_FOCUS_IN) {
            xcb_focus_in_event_t *fi = (xcb_focus_in_event_t *)ev;
            if (fi->detail != XCB_NOTIFY_DETAIL_INFERIOR && fi->detail != XCB_NOTIFY_DETAIL_POINTER) {
                sb_sh_xcb_repeat_reset(&s->xcb_rep);
                sb_sh_focus_on_enter(&s->focus);
            }
            sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_FOCUS, .t_ns = sb_sh_mono_ns() });
        } else if (rt == XCB_FOCUS_OUT) {
            xcb_focus_out_event_t *fo = (xcb_focus_out_event_t *)ev;
            bool non_ptr = fo->detail != XCB_NOTIFY_DETAIL_INFERIOR && fo->detail != XCB_NOTIFY_DETAIL_POINTER;
            if (non_ptr) sb_sh_xcb_repeat_reset(&s->xcb_rep);
            bool real_blur = non_ptr && (fo->mode == XCB_NOTIFY_MODE_NORMAL || fo->mode == XCB_NOTIFY_MODE_WHILE_GRABBED);
            if (real_blur) {
                sb_sh_xkb_compose_reset(s);
                sb_sh_focus_on_leave(&s->focus, sb_sh_mono_ns(), s->daemon_mode, s->visible, s->shown_at_ns);
            }
        } else if (s->xcb_xkb_event_base != 0u && rt == s->xcb_xkb_event_base) {
            sb_sh_xcb_xkb_handle_event(s, ev);
        } else if (s->xcb_randr_event_base != 0u && rt == s->xcb_randr_event_base) {
            if (!xcb_refresh_scale(s) && s->visible) { xcb_recenter_window(s); xcb_flush(s->xcb_conn); }
        } else if (rt == XCB_MAPPING_NOTIFY) {
            xcb_mapping_notify_event_t *mn = (xcb_mapping_notify_event_t *)ev;
            if (mn->request == XCB_MAPPING_KEYBOARD || mn->request == XCB_MAPPING_MODIFIER) {
                sb_sh_xcb_xkb_reload(s, true);
            }
        } else if (rt == XCB_PROPERTY_NOTIFY) {
            xcb_property_notify_event_t *pn = (xcb_property_notify_event_t *)ev;
            if (pn->window == s->xcb_root) {
                if (s->xcb_xkb_rules_atom != XCB_ATOM_NONE && pn->atom == s->xcb_xkb_rules_atom) {
                    sb_sh_xcb_xkb_reload(s, false);
                } else if (pn->atom == XCB_ATOM_RESOURCE_MANAGER) {
                    (void)xcb_refresh_scale(s);
                }
            }
        } else if (rt == XCB_KEY_PRESS) {
            xcb_key_press_event_t *kp = (xcb_key_press_event_t *)ev;
            uint32_t hk_id = 0u;
            if (sb_hk_x11_handle_key_press(s->hk, kp, s->xcb_root, s->hk_recording, &hk_id)) {
                if (sb_sh_xcb_hk_should_fire(&s->xcb_hk_rep, &s->xcb_hk_grab_kc, hk_id, kp->detail, kp->time))
                    sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_HOTKEY, .a = (int32_t)hk_id, .t_ns = sb_sh_mono_ns() });
            } else if (s->xkb_st) {
                uint32_t mask = kp->state & 0xFFu;
                uint32_t locked = mask & (uint32_t)(XCB_MOD_MASK_LOCK | XCB_MOD_MASK_2);
                uint32_t group = ((uint32_t)kp->state >> 13) & 3u;
                xkb_state_update_mask(s->xkb_st, mask & ~locked, 0, locked, 0, 0, group);
                bool is_rep = sb_sh_xcb_repeat_press(&s->xcb_rep, kp->detail, kp->time);
                sb_sh_push_xkb_key(s, kp->detail, sb_hk_xcb_state_to_mods(kp->state), true, is_rep);
            }
        } else if (rt == XCB_KEY_RELEASE) {
            xcb_key_release_event_t *kr = (xcb_key_release_event_t *)ev;
            if (kr->event == s->xcb_win) sb_sh_xcb_repeat_release(&s->xcb_rep, kr->detail, kr->time);
            else if (kr->event == s->xcb_root) sb_sh_xcb_hk_release(&s->xcb_hk_rep, &s->xcb_hk_grab_kc, kr->detail, kr->time);
        } else if (rt == XCB_MOTION_NOTIFY) {
            xcb_motion_notify_event_t *mn = (xcb_motion_notify_event_t *)ev;
            sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_MOVE, .a = (int32_t)((float)mn->event_x / s->scale * 16.0f),
                                          .b = (int32_t)((float)mn->event_y / s->scale * 16.0f), .t_ns = sb_sh_mono_ns() });
        } else if (rt == XCB_LEAVE_NOTIFY) {
            if (sb_sh_xcb_should_clear_hover((const xcb_leave_notify_event_t *)ev, s->xcb_win))
                sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_MOVE, .a = -16, .b = -16, .t_ns = sb_sh_mono_ns() });
        } else if (rt == XCB_BUTTON_PRESS || rt == XCB_BUTTON_RELEASE) {
            xcb_button_press_event_t *bp = (xcb_button_press_event_t *)ev;
            if (bp->detail == 1 || (bp->detail == 3 && rt == XCB_BUTTON_PRESS)) {
                sb_sh_push_ev(s, (HostEvent){ .kind = (rt == XCB_BUTTON_PRESS ? GUI2_EV_DOWN : GUI2_EV_UP),
                                              .mods = sb_sh_normalize_mods(sb_hk_xcb_state_to_mods(bp->state)) | (bp->detail == 3 ? UI_MOD_RIGHT_BUTTON : 0u),
                                              .a = (int32_t)((float)bp->event_x / s->scale * 16.0f),
                                              .b = (int32_t)((float)bp->event_y / s->scale * 16.0f), .t_ns = sb_sh_mono_ns() });
            } else if (rt == XCB_BUTTON_PRESS && (bp->detail == 4 || bp->detail == 5)) {
                sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_SCROLL, .b = (bp->detail == 4 ? 48 * 16 : -48 * 16), .t_ns = sb_sh_mono_ns() });
            }
        }
        free(ev);
    }
}

bool sb_sh_display_show(LinuxShell *s) {
    sb_sh_focus_reset(&s->focus);
    if (s->kind == GUI2_LINUX_SURFACE_WAYLAND) {
        if (!wayland_create_window(s, true)) return false;
        uint32_t bs = sb_sh_wl_buffer_scale(s);
        Gui2LinuxSurfaceDesc sd = { .kind = GUI2_LINUX_SURFACE_WAYLAND, .display_or_conn = s->wl_dpy, .wl_surface = s->wl_surf, .buffer_scale = bs };
        bool ready = gui2_linux_gpu_rebind_surface(s->gpu, &sd, s->w_pt, s->h_pt, s->scale);
        if (!ready) wayland_destroy_window(s);
        return ready;
    }
    if (s->kind == GUI2_LINUX_SURFACE_XCB && s->xcb_conn) {
        sb_sh_xcb_repeat_reset(&s->xcb_rep);
        if (s->gpu) gui2_linux_gpu_resize(s->gpu, s->w_pt, s->h_pt, s->scale);
        xcb_recenter_window(s);
        xcb_map_window(s->xcb_conn, s->xcb_win);
        if (s->xcb_net_active != XCB_ATOM_NONE && s->xcb_root) {
            xcb_client_message_event_t cm = { 0 };
            cm.response_type = XCB_CLIENT_MESSAGE;
            cm.format = 32;
            cm.window = s->xcb_win;
            cm.type = s->xcb_net_active;
            cm.data.data32[0] = 2u; // source indication: pager/launcher
            cm.data.data32[1] = XCB_CURRENT_TIME;
            xcb_send_event(s->xcb_conn, 0, s->xcb_root,
                           XCB_EVENT_MASK_SUBSTRUCTURE_REDIRECT | XCB_EVENT_MASK_SUBSTRUCTURE_NOTIFY,
                           (const char *)&cm);
        }
        xcb_flush(s->xcb_conn);
        return true;
    }
    return false;
}

void sb_sh_display_hide(LinuxShell *s) {
    sb_sh_focus_reset(&s->focus);
    sb_sh_xkb_compose_reset(s);
    if (s->kind == GUI2_LINUX_SURFACE_WAYLAND) {
        wayland_destroy_window(s);
    } else if (s->kind == GUI2_LINUX_SURFACE_XCB && s->xcb_conn) {
        sb_sh_xcb_repeat_reset(&s->xcb_rep);
        xcb_unmap_window(s->xcb_conn, s->xcb_win);
        xcb_flush(s->xcb_conn);
        if (s->gpu) gui2_linux_gpu_release_hidden(s->gpu);
    }
}

void sb_sh_display_apply_size(LinuxShell *s, bool recenter, bool defer_commit) {
    if (s->kind == GUI2_LINUX_SURFACE_XCB && s->xcb_conn && s->xcb_win) {
        uint32_t vals[2] = {
            (uint32_t)lroundf((float)s->w_pt * s->scale),
            (uint32_t)lroundf((float)s->h_pt * s->scale),
        };
        if (vals[0] >= 16u && vals[1] >= 16u) {
            sb_sh_xcb_set_normal_hints(s->xcb_conn, s->xcb_win, 0, 0, vals[0], vals[1], false);
            xcb_configure_window(s->xcb_conn, s->xcb_win, XCB_CONFIG_WINDOW_WIDTH | XCB_CONFIG_WINDOW_HEIGHT, vals);
            if (s->xcb_kde_blur != XCB_ATOM_NONE) {
                uint32_t blur_rect[4] = { 0, 0, vals[0], vals[1] };
                xcb_change_property(s->xcb_conn, XCB_PROP_MODE_REPLACE, s->xcb_win,
                                    s->xcb_kde_blur, XCB_ATOM_CARDINAL, 32, 4, blur_rect);
            }
            if (recenter && s->visible) xcb_recenter_window(s);
            xcb_flush(s->xcb_conn);
        }
    } else if (s->kind == GUI2_LINUX_SURFACE_WAYLAND && (s->xdg_top || s->wl_layer_surf) && s->wl_surf) {
        uint32_t bs = sb_sh_wl_buffer_scale(s);
        int32_t lw = 0, lh = 0;
        sb_sh_wayland_surface_dims_ex(s->w_pt, s->h_pt, s->ui_scale, s->scale, bs, s->wl_viewport != NULL, &lw, &lh, NULL, NULL);
        if (lw >= 16 && lh >= 16) {
            if (s->wl_viewport) sb_wp_viewport_set_destination(s->wl_viewport, lw, lh);
            if (s->wl_layer_surf) {
                sb_zwlr_layer_surface_v1_set_size(s->wl_layer_surf, (uint32_t)lw, (uint32_t)lh);
            } else {
                xdg_set_fixed_bounds(s, lw, lh);
            }
            // When defer_commit is true (sync_tx), the immediately following swapchain present
            // commits the new min/max size atomically with the resized buffer.
            if (!defer_commit) {
                wl_surface_commit(s->wl_surf);
                if (s->wl_dpy) wl_display_flush(s->wl_dpy);
            }
        }
    }
}

void sb_sh_display_apply_scale(LinuxShell *s) {
    // Defer the Wayland commit while visible so size/viewport bounds land with the resized buffer.
    sb_sh_display_apply_size(s, true, s->visible);
    sb_sh_wl_ime_sync_cursor(s);
}
void sb_sh_display_ime_cursor(LinuxShell *s) { sb_sh_wl_ime_sync_cursor(s); }

void sb_sh_display_flush_present(LinuxShell *s) {
    if (s->kind == GUI2_LINUX_SURFACE_WAYLAND && s->wl_dpy) wl_display_flush(s->wl_dpy);
}

void sb_sh_display_pump(LinuxShell *s) {
    // Drain pending Wayland events first so a queued release, leave, or rate == 0 stops repeat.
    if (s->kind == GUI2_LINUX_SURFACE_WAYLAND && s->wl_dpy) {
        wl_display_dispatch_pending(s->wl_dpy);
        wl_display_flush(s->wl_dpy);
    } else if (s->kind == GUI2_LINUX_SURFACE_XCB && s->xcb_conn) {
        pump_xcb_events(s);
    }
    uint32_t rep_kc = 0u;
    if (s->kind == GUI2_LINUX_SURFACE_WAYLAND && s->visible &&
        sb_sh_wl_repeat_take(&s->wl_rep, sb_sh_mono_ns(), &rep_kc)) {
        sb_sh_push_xkb_key(s, rep_kc, 0, false, true);
    }
    sb_sh_flush_pending_blur(s, true);
}

int sb_sh_display_fd(LinuxShell *s) {
    if (s->kind == GUI2_LINUX_SURFACE_WAYLAND && s->wl_dpy) return wl_display_get_fd(s->wl_dpy);
    if (s->kind == GUI2_LINUX_SURFACE_XCB && s->xcb_conn) return xcb_get_file_descriptor(s->xcb_conn);
    return -1;
}

bool sb_sh_wayland_prepare_read(LinuxShell *s) {
    if (s->kind != GUI2_LINUX_SURFACE_WAYLAND || !s->wl_dpy) return false;
    int spins = 0;
    while (wl_display_prepare_read(s->wl_dpy) != 0) {
        if (wl_display_dispatch_pending(s->wl_dpy) < 0 || ++spins >= 32) return false;
    }
    wl_display_flush(s->wl_dpy);
    return true;
}

void sb_sh_wayland_cancel_read(LinuxShell *s) {
    if (s->wl_dpy) wl_display_cancel_read(s->wl_dpy);
}

void sb_sh_display_finish_poll(LinuxShell *s, bool wl_prepared, int poll_r, short revents) {
    if (wl_prepared) {
        if (poll_r > 0 && (revents & (POLLERR | POLLHUP | POLLNVAL))) {
            wl_display_cancel_read(s->wl_dpy);
            s->closed = true;
            sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_QUIT, .t_ns = sb_sh_mono_ns() });
        } else if (poll_r > 0 && (revents & POLLIN)) {
            if (wl_display_read_events(s->wl_dpy) < 0 || wl_display_dispatch_pending(s->wl_dpy) < 0) {
                s->closed = true;
                sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_QUIT, .t_ns = sb_sh_mono_ns() });
            }
        } else {
            wl_display_cancel_read(s->wl_dpy);
        }
    }
    if (poll_r > 0 && s->kind == GUI2_LINUX_SURFACE_XCB) {
        if (revents & (POLLERR | POLLHUP | POLLNVAL)) {
            s->closed = true;
            sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_QUIT, .t_ns = sb_sh_mono_ns() });
        } else if (revents & POLLIN) {
            pump_xcb_events(s);
        }
    }
    sb_sh_flush_pending_blur(s, false);
}
