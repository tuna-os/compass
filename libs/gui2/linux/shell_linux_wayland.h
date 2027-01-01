// Wayland layer-shell overlay, transparent click-outside backdrop, and fractional-scale
// helpers included exclusively by shell_linux_display.c.
#pragma once

#include "shell_linux_internal.h"
#include "shell_linux_wayland_proto.h"
#define SB_SH_IME_WAYLAND_PROTO
#define SB_SH_IME_WAYLAND_SHELL
#include "shell_linux_ime.h"
#define SB_WL_CLIP_OFFER_SHELL
#include "wl_clip_offer.h"
#include <dlfcn.h>
#include <math.h>
#include <poll.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>

static inline uint32_t sb_sh_wl_buffer_scale(const LinuxShell *s) {
    if (s->wl_viewport) return 1u;
    int sc_i = (int)roundf(s->base_scale > 0.0f ? s->base_scale : 1.0f);
    if (sc_i > 1 && s->wl_surf && wl_surface_get_version(s->wl_surf) >= 3u) return (uint32_t)sc_i;
    return 1u;
}

static inline bool sb_sh_wl_wants_layer_shell(const LinuxShell *s) {
    return sb_sh_wayland_use_layer_shell(
        s->wl_layer_shell != NULL, s->daemon_mode, getenv("SWITCHBLADE_WAYLAND_LAYER_SHELL"));
}

static inline void sb_sh_wl_bind_ext_global(
    LinuxShell *s, struct wl_registry *reg, uint32_t name, const char *iface, uint32_t ver
) {
    if (strcmp(iface, wl_shm_interface.name) == 0 && !s->wl_shm) {
        s->wl_shm = wl_registry_bind(reg, name, &wl_shm_interface, 1u);
    } else if (strcmp(iface, sb_wp_viewporter_interface.name) == 0 && !s->wl_viewporter) {
        s->wl_viewporter = wl_registry_bind(reg, name, &sb_wp_viewporter_interface, 1u);
    } else if (strcmp(iface, sb_wp_fractional_scale_manager_v1_interface.name) == 0 && !s->wl_frac_mgr) {
        s->wl_frac_mgr = wl_registry_bind(reg, name, &sb_wp_fractional_scale_manager_v1_interface, 1u);
    } else if (strcmp(iface, sb_zwlr_layer_shell_v1_interface.name) == 0 && !s->wl_layer_shell) {
        uint32_t bind_ver = ver < 4u ? ver : 4u;
        s->wl_layer_shell = wl_registry_bind(reg, name, &sb_zwlr_layer_shell_v1_interface, bind_ver);
        s->wl_layer_shell_ver = bind_ver;
    } else if (strcmp(iface, sb_zwp_text_input_manager_v3_interface.name) == 0 && !s->wl_ti_mgr) {
        s->wl_ti_mgr = wl_registry_bind(reg, name, &sb_zwp_text_input_manager_v3_interface, 1u);
        sb_sh_wl_ime_maybe_create(s);
    } else if (strcmp(iface, sb_wp_cursor_shape_manager_v1_interface.name) == 0 && !s->wl_cursor_shape_mgr) {
        s->wl_cursor_shape_mgr = wl_registry_bind(reg, name, &sb_wp_cursor_shape_manager_v1_interface, 1u);
    } else if (strcmp(iface, "ext_data_control_manager_v1") == 0 ||
               strcmp(iface, "zwlr_data_control_manager_v1") == 0) {
        s->wl_has_data_control = true;
    } else if (strcmp(iface, wl_data_device_manager_interface.name) == 0) {
        sb_sh_wl_clip_bind_mgr(s, reg, name, ver);
    }
}

static inline bool sb_sh_wl_is_backdrop_surface(const LinuxShell *s, const struct wl_surface *surf) {
    if (!s || !surf) return false;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_backdrops[i].surf == surf) return true;
    }
    return false;
}

static SbWlBackdrop *sb_sh_wl_backdrop_find_layer(LinuxShell *s, const struct sb_zwlr_layer_surface_v1 *ls) {
    if (!ls) return NULL;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_backdrops[i].layer == ls) return &s->wl_backdrops[i];
    }
    return NULL;
}

static void sb_sh_wl_backdrop_destroy_slot(LinuxShell *s, SbWlBackdrop *b) {
    if (b->surf && s->wl_ptr_surf == b->surf) s->wl_ptr_surf = NULL;
    if (b->viewport) { sb_wp_viewport_destroy(b->viewport); b->viewport = NULL; }
    if (b->layer) { sb_zwlr_layer_surface_v1_destroy(b->layer); b->layer = NULL; }
    if (b->surf) { wl_surface_destroy(b->surf); b->surf = NULL; }
    b->output_name = 0u;
    b->has_output = false;
    b->configured = false;
}

// The immutable 1x1 wl_buffer is shared across all active backdrop surfaces; destroy it only
// after the last backdrop surface has been destroyed.
static void sb_sh_wl_backdrop_maybe_free_buf(LinuxShell *s) {
    if (!s->wl_backdrop_buf) return;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_backdrops[i].surf) return;
    }
    wl_buffer_destroy(s->wl_backdrop_buf);
    s->wl_backdrop_buf = NULL;
}

static void sb_sh_wl_backdrop_destroy(LinuxShell *s) {
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        sb_sh_wl_backdrop_destroy_slot(s, &s->wl_backdrops[i]);
    }
    if (s->wl_backdrop_buf) { wl_buffer_destroy(s->wl_backdrop_buf); s->wl_backdrop_buf = NULL; }
}

static void sb_sh_wl_recompute_out_scale(LinuxShell *s) {
    int32_t best = 1;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_outputs[i].proxy && s->wl_outputs[i].scale > best) {
            best = s->wl_outputs[i].scale;
        }
    }
    s->wl_out_scale = best;
}

static void sb_sh_wl_out_geom(void *d, struct wl_output *o, int32_t x, int32_t y, int32_t pw, int32_t ph, int32_t sp, const char *mk, const char *md, int32_t tr) {
    (void)d;(void)o;(void)x;(void)y;(void)pw;(void)ph;(void)sp;(void)mk;(void)md;(void)tr;
}
static void sb_sh_wl_out_mode(void *d, struct wl_output *o, uint32_t f, int32_t w, int32_t h, int32_t r) {
    (void)d;(void)o;(void)f;(void)w;(void)h;(void)r;
}
static void sb_sh_wl_out_done(void *d, struct wl_output *o) { (void)d;(void)o; }
static void sb_sh_wl_out_scale(void *d, struct wl_output *o, int32_t factor) {
    LinuxShell *s = (LinuxShell *)d;
    if (factor < 1 || factor > 4) return;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_outputs[i].proxy == o) {
            s->wl_outputs[i].scale = factor;
            sb_sh_wl_recompute_out_scale(s);
            return;
        }
    }
}
static const struct wl_output_listener sb_sh_wl_out_l = {
    .geometry = sb_sh_wl_out_geom,
    .mode     = sb_sh_wl_out_mode,
    .done     = sb_sh_wl_out_done,
    .scale    = sb_sh_wl_out_scale,
};

static void sb_sh_wl_output_release_proxy(struct wl_output *o) {
    if (wl_output_get_version(o) >= WL_OUTPUT_RELEASE_SINCE_VERSION) wl_output_release(o);
    else wl_output_destroy(o);
}

// Binds a newly advertised wl_output into a fixed non-moving slot. Does not map a backdrop
// while the panel is already visible so nothing can stack above it; the next show covers it.
static void sb_sh_wl_output_add(LinuxShell *s, struct wl_registry *reg, uint32_t name, uint32_t ver) {
    int free_idx = -1;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_outputs[i].proxy) {
            if (s->wl_outputs[i].name == name) return;
        } else if (free_idx < 0) {
            free_idx = (int)i;
        }
    }
    if (free_idx < 0) return;
    struct wl_output *o = wl_registry_bind(reg, name, &wl_output_interface, ver < 3u ? ver : 3u);
    if (!o) return;
    s->wl_outputs[free_idx].name = name;
    s->wl_outputs[free_idx].proxy = o;
    s->wl_outputs[free_idx].scale = 1;
    wl_output_add_listener(o, &sb_sh_wl_out_l, s);
}

static void sb_sh_wl_output_remove(LinuxShell *s, uint32_t name) {
    bool removed_backdrop = false;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_backdrops[i].has_output && s->wl_backdrops[i].output_name == name) {
            sb_sh_wl_backdrop_destroy_slot(s, &s->wl_backdrops[i]);
            removed_backdrop = true;
        }
    }
    if (removed_backdrop) sb_sh_wl_backdrop_maybe_free_buf(s);
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_outputs[i].proxy && s->wl_outputs[i].name == name) {
            sb_sh_wl_output_release_proxy(s->wl_outputs[i].proxy);
            s->wl_outputs[i].proxy = NULL;
            s->wl_outputs[i].name = 0u;
            s->wl_outputs[i].scale = 0;
            sb_sh_wl_recompute_out_scale(s);
        }
    }
}

static void sb_sh_wl_outputs_destroy(LinuxShell *s) {
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_outputs[i].proxy) {
            sb_sh_wl_output_release_proxy(s->wl_outputs[i].proxy);
            s->wl_outputs[i].proxy = NULL;
            s->wl_outputs[i].name = 0u;
            s->wl_outputs[i].scale = 0;
        }
    }
    s->wl_out_scale = 1;
}

static struct wl_buffer *sb_sh_wl_make_transparent_1x1(struct wl_shm *shm) {
    if (!shm) return NULL;
    int fd = memfd_create("switchblade-backdrop", MFD_CLOEXEC);
    if (fd < 0) return NULL;
    // ftruncate zero-fills the 4-byte ARGB8888 pixel (fully transparent).
    if (ftruncate(fd, 4) != 0) { close(fd); return NULL; }
    struct wl_shm_pool *pool = wl_shm_create_pool(shm, fd, 4);
    close(fd);
    if (!pool) return NULL;
    struct wl_buffer *buf = wl_shm_pool_create_buffer(pool, 0, 1, 1, 4, WL_SHM_FORMAT_ARGB8888);
    wl_shm_pool_destroy(pool);
    return buf;
}

static void sb_sh_wl_backdrop_cfg(
    void *d, struct sb_zwlr_layer_surface_v1 *ls, uint32_t serial, uint32_t w, uint32_t h
) {
    LinuxShell *s = (LinuxShell *)d;
    sb_zwlr_layer_surface_v1_ack_configure(ls, serial);
    SbWlBackdrop *b = sb_sh_wl_backdrop_find_layer(s, ls);
    if (!b || w == 0u || h == 0u || !b->surf || !s->wl_backdrop_buf || !b->viewport) return;
    sb_wp_viewport_set_destination(b->viewport, (int32_t)w, (int32_t)h);
    wl_surface_attach(b->surf, s->wl_backdrop_buf, 0, 0);
    if (wl_surface_get_version(b->surf) >= 4u) {
        wl_surface_damage_buffer(b->surf, 0, 0, 1, 1);
    } else {
        wl_surface_damage(b->surf, 0, 0, (int32_t)w, (int32_t)h);
    }
    wl_surface_commit(b->surf);
    b->configured = true;
    if (s->wl_dpy) wl_display_flush(s->wl_dpy);
}

static void sb_sh_wl_backdrop_closed(void *d, struct sb_zwlr_layer_surface_v1 *ls) {
    LinuxShell *s = (LinuxShell *)d;
    SbWlBackdrop *b = sb_sh_wl_backdrop_find_layer(s, ls);
    if (!b) return;
    sb_sh_wl_backdrop_destroy_slot(s, b);
    sb_sh_wl_backdrop_maybe_free_buf(s);
}

static const struct sb_zwlr_layer_surface_v1_listener sb_sh_wl_backdrop_l = {
    .configure = sb_sh_wl_backdrop_cfg,
    .closed    = sb_sh_wl_backdrop_closed,
};

static bool sb_sh_wl_backdrop_create_one(
    LinuxShell *s, SbWlBackdrop *b, struct wl_output *out, bool has_output, uint32_t output_name
) {
    b->output_name = output_name;
    b->has_output = has_output;
    b->configured = false;
    b->surf = wl_compositor_create_surface(s->wl_comp);
    if (!b->surf) { sb_sh_wl_backdrop_destroy_slot(s, b); return false; }
    b->viewport = sb_wp_viewporter_get_viewport(s->wl_viewporter, b->surf);
    if (!b->viewport) { sb_sh_wl_backdrop_destroy_slot(s, b); return false; }
    b->layer = sb_zwlr_layer_shell_v1_get_layer_surface(
        s->wl_layer_shell, b->surf, out, SB_WLR_LAYER_OVERLAY, "switchblade-backdrop");
    if (!b->layer) { sb_sh_wl_backdrop_destroy_slot(s, b); return false; }
    sb_zwlr_layer_surface_v1_add_listener(b->layer, &sb_sh_wl_backdrop_l, s);
    sb_zwlr_layer_surface_v1_set_anchor(
        b->layer,
        SB_WLR_ANCHOR_TOP | SB_WLR_ANCHOR_BOTTOM | SB_WLR_ANCHOR_LEFT | SB_WLR_ANCHOR_RIGHT);
    sb_zwlr_layer_surface_v1_set_size(b->layer, 0u, 0u);
    sb_zwlr_layer_surface_v1_set_exclusive_zone(b->layer, -1);
    sb_zwlr_layer_surface_v1_set_keyboard_interactivity(b->layer, SB_WLR_KBD_NONE);
    wl_surface_commit(b->surf);
    return true;
}

// Creates one transparent fullscreen click-catcher per bound wl_output on LAYER_OVERLAY (falling
// back to a single NULL-output backdrop when no wl_output is bound yet) so clicks on any monitor
// dismiss the panel, even above fullscreen windows. All are created, committed, and mapped before
// the panel's own LAYER_OVERLAY surface so they stack underneath it, sharing one 1x1 wl_shm buffer
// stretched with wp_viewport. Returns true only when every target output received a backdrop.
static bool sb_sh_wl_backdrop_create(LinuxShell *s) {
    sb_sh_wl_backdrop_destroy(s);
    if (!s->wl_comp || !s->wl_layer_shell || !s->wl_shm || !s->wl_viewporter) return false;
    s->wl_backdrop_buf = sb_sh_wl_make_transparent_1x1(s->wl_shm);
    if (!s->wl_backdrop_buf) return false;
    uint32_t n_outputs = 0u;
    bool all_ok = true;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (!s->wl_outputs[i].proxy) continue;
        n_outputs++;
        if (!sb_sh_wl_backdrop_create_one(
                s, &s->wl_backdrops[i], s->wl_outputs[i].proxy, true, s->wl_outputs[i].name)) {
            all_ok = false;
        }
    }
    if (n_outputs == 0u) {
        all_ok = sb_sh_wl_backdrop_create_one(s, &s->wl_backdrops[0], NULL, false, 0u);
    }
    sb_sh_wl_backdrop_maybe_free_buf(s);
    return all_ok;
}

static inline bool sb_sh_wl_ready(const LinuxShell *s) {
    if (!s->configured) return false;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_backdrops[i].layer && !s->wl_backdrops[i].configured) return false;
    }
    return true;
}

static inline bool sb_sh_wl_finish_wait(LinuxShell *s) {
    if (!s->configured) return false;
    bool dropped = false;
    for (uint32_t i = 0u; i < SB_MAX_WL_OUTPUTS; i++) {
        if (s->wl_backdrops[i].layer && !s->wl_backdrops[i].configured) {
            // Never leave an unmapped backdrop to map later above the panel on LAYER_OVERLAY.
            sb_sh_wl_backdrop_destroy_slot(s, &s->wl_backdrops[i]);
            dropped = true;
        }
    }
    if (dropped) {
        sb_sh_wl_backdrop_maybe_free_buf(s);
        if (s->wl_layer_surf && s->wl_layer_shell_ver >= 4u) {
            sb_zwlr_layer_surface_v1_set_keyboard_interactivity(s->wl_layer_surf, SB_WLR_KBD_ON_DEMAND);
        }
    }
    return true;
}

static void sb_sh_wl_layer_cfg(
    void *d, struct sb_zwlr_layer_surface_v1 *ls, uint32_t serial, uint32_t w, uint32_t h
) {
    // The launcher is unanchored (centered) and owns its logical size (including compact-panel
    // height transitions), so ack the configure without letting stale echoes clobber w_pt/h_pt.
    (void)w; (void)h;
    LinuxShell *s = (LinuxShell *)d;
    sb_zwlr_layer_surface_v1_ack_configure(ls, serial);
    s->configured = true;
}

static void sb_sh_wl_layer_closed(void *d, struct sb_zwlr_layer_surface_v1 *ls) {
    (void)ls;
    LinuxShell *s = (LinuxShell *)d;
    if (s->daemon_mode) {
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_BLUR, .t_ns = sb_sh_mono_ns() });
    } else {
        s->closed = true;
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_QUIT, .t_ns = sb_sh_mono_ns() });
    }
}

static const struct sb_zwlr_layer_surface_v1_listener sb_sh_wl_layer_l = {
    .configure = sb_sh_wl_layer_cfg,
    .closed    = sb_sh_wl_layer_closed,
};

static bool sb_sh_wl_attach_layer_role(LinuxShell *s, int32_t lw, int32_t lh, bool want_backdrop) {
    bool has_backdrop = (want_backdrop && s->daemon_mode) ? sb_sh_wl_backdrop_create(s) : false;
    s->wl_layer_surf = sb_zwlr_layer_shell_v1_get_layer_surface(
        s->wl_layer_shell, s->wl_surf, NULL, SB_WLR_LAYER_OVERLAY, "compass");
    if (!s->wl_layer_surf) {
        sb_sh_wl_backdrop_destroy(s);
        return false;
    }
    sb_zwlr_layer_surface_v1_add_listener(s->wl_layer_surf, &sb_sh_wl_layer_l, s);
    sb_zwlr_layer_surface_v1_set_anchor(s->wl_layer_surf, 0u);
    sb_zwlr_layer_surface_v1_set_exclusive_zone(s->wl_layer_surf, 0);
    sb_zwlr_layer_surface_v1_set_margin(s->wl_layer_surf, 0, 0, 0, 0);
    sb_zwlr_layer_surface_v1_set_size(s->wl_layer_surf, (uint32_t)lw, (uint32_t)lh);
    // With a click-catcher backdrop, EXCLUSIVE guarantees immediate keyboard focus on summon
    // across wlroots/Sway/Hyprland/Niri/KWin while clicks outside still dismiss. Without a
    // backdrop, prefer ON_DEMAND (v4+) so clicking another window triggers wl_keyboard.leave.
    uint32_t kbd = (has_backdrop || s->wl_layer_shell_ver < 4u)
                   ? SB_WLR_KBD_EXCLUSIVE : SB_WLR_KBD_ON_DEMAND;
    sb_zwlr_layer_surface_v1_set_keyboard_interactivity(s->wl_layer_surf, kbd);
    return true;
}

static void sb_sh_wl_frac_preferred_scale(
    void *d, struct sb_wp_fractional_scale_v1 *fs, uint32_t scale_120
) {
    (void)fs;
    LinuxShell *s = (LinuxShell *)d;
    s->wl_frac_scale_120 = scale_120;
    uint32_t surf_ver = s->wl_surf ? wl_surface_get_version(s->wl_surf) : 1u;
    float next_base = sb_sh_wayland_pick_scale(
        getenv("SWITCHBLADE_SCALE"), s->wl_viewport != NULL,
        s->wl_frac_scale_120, s->wl_out_scale, surf_ver, NULL);
    if (fabsf(next_base - s->base_scale) < 0.001f) return;
    s->base_scale = next_base;
    s->scale = s->base_scale * (s->ui_scale > 0.0f ? s->ui_scale : 1.0f);
    if (s->gpu && s->visible) {
        sb_sh_display_apply_size(s, false, true);
        gui2_linux_gpu_resize(s->gpu, s->w_pt, s->h_pt, s->scale);
        uint64_t now = sb_sh_mono_ns();
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_RESIZE, .a = (int32_t)(s->w_pt * 16u), .b = (int32_t)(s->h_pt * 16u), .t_ns = now });
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_TICK, .a = GUI2_TICK_ANIMATION, .t_ns = now });
    }
}

static const struct sb_wp_fractional_scale_v1_listener sb_sh_wl_frac_l = {
    .preferred_scale = sb_sh_wl_frac_preferred_scale,
};

// Attaches wp_viewport (and wp_fractional_scale_v1 when both globals exist), updates
// base_scale/scale and wl_surface buffer_scale, and returns the clamped logical size.
static inline void sb_sh_wl_setup_surface_scale(LinuxShell *s, int32_t *out_lw, int32_t *out_lh) {
    if (s->wl_viewporter) {
        s->wl_viewport = sb_wp_viewporter_get_viewport(s->wl_viewporter, s->wl_surf);
    }
    if (s->wl_frac_mgr && s->wl_viewport) {
        s->wl_frac_scale = sb_wp_fractional_scale_manager_v1_get_fractional_scale(s->wl_frac_mgr, s->wl_surf);
        if (s->wl_frac_scale) sb_wp_fractional_scale_v1_add_listener(s->wl_frac_scale, &sb_sh_wl_frac_l, s);
    }
    uint32_t surf_ver = wl_surface_get_version(s->wl_surf);
    uint32_t bs = 1u;
    s->base_scale = sb_sh_wayland_pick_scale(
        getenv("SWITCHBLADE_SCALE"), s->wl_viewport != NULL,
        s->wl_frac_scale_120, s->wl_out_scale, surf_ver, &bs);
    s->scale = s->base_scale * (s->ui_scale > 0.0f ? s->ui_scale : 1.0f);
    if (surf_ver >= 3u) wl_surface_set_buffer_scale(s->wl_surf, (int32_t)bs);
    int32_t lw = 0, lh = 0;
    sb_sh_wayland_surface_dims_ex(
        s->w_pt, s->h_pt, s->ui_scale, s->scale, bs, s->wl_viewport != NULL,
        &lw, &lh, NULL, NULL);
    if (lw < 16) lw = 16;
    if (lh < 16) lh = 16;
    if (s->wl_viewport) sb_wp_viewport_set_destination(s->wl_viewport, lw, lh);
    if (out_lw) *out_lw = lw;
    if (out_lh) *out_lh = lh;
}

static inline void sb_sh_wl_destroy_surface_exts(LinuxShell *s) {
    sb_sh_wl_ime_on_hide(s);
    sb_sh_wl_clip_on_blur(s);
    if (s->wl_ptr_surf && s->wl_ptr_surf == s->wl_surf) s->wl_ptr_surf = NULL;
    s->wl_ptr_down = false;
    // Destroy non-focusable LAYER_OVERLAY backdrops before unmapping the panel so compositors
    // like Hyprland do not hit-test a lingering backdrop during refocus and jump workspaces.
    sb_sh_wl_backdrop_destroy(s);
    if (s->wl_layer_surf) { sb_zwlr_layer_surface_v1_destroy(s->wl_layer_surf); s->wl_layer_surf = NULL; }
    if (s->wl_frac_scale) { sb_wp_fractional_scale_v1_destroy(s->wl_frac_scale); s->wl_frac_scale = NULL; }
    if (s->wl_viewport) { sb_wp_viewport_destroy(s->wl_viewport); s->wl_viewport = NULL; }
}

// ---- Wayland default pointer cursor (wp_cursor_shape_v1, with libwayland-cursor fallback) ----

// ABI-frozen libwayland-cursor structs (matches <wayland-cursor.h> since Wayland 1.0).
typedef struct SbWlCursorImage {
    uint32_t width;
    uint32_t height;
    uint32_t hotspot_x;
    uint32_t hotspot_y;
    uint32_t delay;
} SbWlCursorImage;

typedef struct SbWlCursor {
    unsigned int      image_count;
    SbWlCursorImage **images;
    char             *name;
} SbWlCursor;

typedef struct SbWlCursorApi {
    bool probed;
    bool ready;
    struct wl_cursor_theme *(*theme_load)(const char *name, int size, struct wl_shm *shm);
    void                    (*theme_destroy)(struct wl_cursor_theme *theme);
    SbWlCursor             *(*theme_get_cursor)(struct wl_cursor_theme *theme, const char *name);
    struct wl_buffer       *(*image_get_buffer)(SbWlCursorImage *image);
} SbWlCursorApi;

static SbWlCursorApi g_sb_wl_cursor_api = { 0 };

static inline bool sb_sh_wl_cursor_sym(void *dl, const char *name, void *dst, size_t sz) {
    void *p = dlsym(dl, name);
    if (!p) return false;
    memcpy(dst, &p, sz);
    return true;
}

static inline const SbWlCursorApi *sb_sh_wl_cursor_api(void) {
    if (g_sb_wl_cursor_api.probed) return g_sb_wl_cursor_api.ready ? &g_sb_wl_cursor_api : NULL;
    g_sb_wl_cursor_api.probed = true;
    // Loaded lazily and intentionally left open so we add no hard DT_NEEDED on libwayland-cursor.
    void *dl = dlopen("libwayland-cursor.so.0", RTLD_LAZY | RTLD_LOCAL);
    if (!dl) return NULL;
    if (!sb_sh_wl_cursor_sym(dl, "wl_cursor_theme_load", &g_sb_wl_cursor_api.theme_load, sizeof(g_sb_wl_cursor_api.theme_load)) ||
        !sb_sh_wl_cursor_sym(dl, "wl_cursor_theme_destroy", &g_sb_wl_cursor_api.theme_destroy, sizeof(g_sb_wl_cursor_api.theme_destroy)) ||
        !sb_sh_wl_cursor_sym(dl, "wl_cursor_theme_get_cursor", &g_sb_wl_cursor_api.theme_get_cursor, sizeof(g_sb_wl_cursor_api.theme_get_cursor)) ||
        !sb_sh_wl_cursor_sym(dl, "wl_cursor_image_get_buffer", &g_sb_wl_cursor_api.image_get_buffer, sizeof(g_sb_wl_cursor_api.image_get_buffer))) {
        return NULL;
    }
    g_sb_wl_cursor_api.ready = true;
    return &g_sb_wl_cursor_api;
}

static inline int sb_sh_wl_cursor_base_size(const char *env_size) {
    if (!env_size || !env_size[0]) return 24;
    char *end = NULL;
    long v = strtol(env_size, &end, 10);
    if (end == env_size || *end != '\0' || v < 8 || v > 128) return 24;
    return (int)v;
}

static inline void sb_sh_wl_cursor_release_ptr(LinuxShell *s) {
    if (s && s->wl_cursor_shape_dev) {
        sb_wp_cursor_shape_device_v1_destroy(s->wl_cursor_shape_dev);
        s->wl_cursor_shape_dev = NULL;
    }
}

static inline void sb_sh_wl_cursor_destroy(LinuxShell *s) {
    if (!s) return;
    sb_sh_wl_cursor_release_ptr(s);
    if (s->wl_cursor_shape_mgr) {
        sb_wp_cursor_shape_manager_v1_destroy(s->wl_cursor_shape_mgr);
        s->wl_cursor_shape_mgr = NULL;
    }
    if (s->wl_cursor_surf) {
        wl_surface_destroy(s->wl_cursor_surf);
        s->wl_cursor_surf = NULL;
    }
    if (s->wl_cursor_theme) {
        if (g_sb_wl_cursor_api.ready && g_sb_wl_cursor_api.theme_destroy) {
            g_sb_wl_cursor_api.theme_destroy(s->wl_cursor_theme);
        }
        s->wl_cursor_theme = NULL;
    }
    s->wl_cursor_theme_size = 0;
}

// Wayland leaves the pointer image undefined on wl_pointer.enter; restore the default arrow
// on both the panel and its click-away backdrop so a hidden or I-beam cursor never leaks in.
static inline void sb_sh_wl_cursor_set_default(LinuxShell *s, struct wl_pointer *p, uint32_t serial) {
    if (!s || !p) return;
    if (s->wl_cursor_shape_mgr) {
        if (!s->wl_cursor_shape_dev) {
            s->wl_cursor_shape_dev = sb_wp_cursor_shape_manager_v1_get_pointer(s->wl_cursor_shape_mgr, p);
        }
        if (s->wl_cursor_shape_dev) {
            sb_wp_cursor_shape_device_v1_set_shape(s->wl_cursor_shape_dev, serial, SB_WP_CURSOR_SHAPE_DEFAULT);
            if (s->wl_dpy) wl_display_flush(s->wl_dpy);
            return;
        }
    }
    if (!s->wl_comp || !s->wl_shm) return;
    const SbWlCursorApi *api = sb_sh_wl_cursor_api();
    if (!api) return;
    if (!s->wl_cursor_surf) {
        s->wl_cursor_surf = wl_compositor_create_surface(s->wl_comp);
        if (!s->wl_cursor_surf) return;
    }
    uint32_t surf_ver = wl_surface_get_version(s->wl_cursor_surf);
    int sc = 1;
    if (surf_ver >= 3u) {
        int raw_sc = s->wl_out_scale > 0 ? s->wl_out_scale : (int)lroundf(s->base_scale > 0.0f ? s->base_scale : 1.0f);
        if (raw_sc < 1) raw_sc = 1;
        if (raw_sc > 4) raw_sc = 4;
        sc = raw_sc;
    }
    int px = sb_sh_wl_cursor_base_size(getenv("XCURSOR_SIZE")) * sc;
    if (!s->wl_cursor_theme || s->wl_cursor_theme_size != px) {
        if (s->wl_cursor_theme) {
            api->theme_destroy(s->wl_cursor_theme);
            s->wl_cursor_theme = NULL;
        }
        const char *theme = getenv("XCURSOR_THEME");
        if (theme && !theme[0]) theme = NULL;
        s->wl_cursor_theme = api->theme_load(theme, px, s->wl_shm);
        s->wl_cursor_theme_size = s->wl_cursor_theme ? px : 0;
        if (!s->wl_cursor_theme) return;
    }
    SbWlCursor *cur = api->theme_get_cursor(s->wl_cursor_theme, "default");
    if (!cur || cur->image_count == 0u || !cur->images || !cur->images[0]) {
        cur = api->theme_get_cursor(s->wl_cursor_theme, "left_ptr");
    }
    if (!cur || cur->image_count == 0u || !cur->images || !cur->images[0]) return;
    SbWlCursorImage *img = cur->images[0];
    struct wl_buffer *buf = api->image_get_buffer(img);
    if (!buf) return;
    int32_t hx = (int32_t)(img->hotspot_x / (uint32_t)sc);
    int32_t hy = (int32_t)(img->hotspot_y / (uint32_t)sc);
    wl_pointer_set_cursor(p, serial, s->wl_cursor_surf, hx, hy);
    if (surf_ver >= 3u) wl_surface_set_buffer_scale(s->wl_cursor_surf, sc);
    wl_surface_attach(s->wl_cursor_surf, buf, 0, 0);
    if (surf_ver >= 4u) {
        wl_surface_damage_buffer(s->wl_cursor_surf, 0, 0, (int32_t)img->width, (int32_t)img->height);
    } else {
        wl_surface_damage(s->wl_cursor_surf, 0, 0, (int32_t)img->width, (int32_t)img->height);
    }
    wl_surface_commit(s->wl_cursor_surf);
    if (s->wl_dpy) wl_display_flush(s->wl_dpy);
}

static inline void sb_sh_wl_destroy_ext_globals(LinuxShell *s) {
    sb_sh_wl_clip_destroy(s);
    sb_sh_wl_cursor_destroy(s);
    if (s->wl_frac_mgr) { sb_wp_fractional_scale_manager_v1_destroy(s->wl_frac_mgr); s->wl_frac_mgr = NULL; }
    if (s->wl_viewporter) { sb_wp_viewporter_destroy(s->wl_viewporter); s->wl_viewporter = NULL; }
    if (s->wl_layer_shell) { sb_zwlr_layer_shell_v1_destroy(s->wl_layer_shell); s->wl_layer_shell = NULL; }
    if (s->wl_shm) { wl_shm_destroy(s->wl_shm); s->wl_shm = NULL; }
    s->wl_layer_shell_ver = 0u;
}

// Non-blocking drain of already-readable Wayland events so a queued wl_keyboard.enter
// cancels a due pending blur even if the main thread stalled past SB_BLUR_DEBOUNCE_NS.
static inline void sb_sh_wl_drain_nonblock(LinuxShell *s) {
    if (!s->wl_dpy) return;
    int spins = 0;
    while (wl_display_prepare_read(s->wl_dpy) != 0) {
        if (wl_display_dispatch_pending(s->wl_dpy) < 0 || ++spins >= 32) return;
    }
    struct pollfd pfd = { .fd = wl_display_get_fd(s->wl_dpy), .events = POLLIN };
    int pr = poll(&pfd, 1, 0);
    if (pr > 0 && (pfd.revents & POLLIN)) {
        if (wl_display_read_events(s->wl_dpy) >= 0) {
            (void)wl_display_dispatch_pending(s->wl_dpy);
        }
    } else {
        wl_display_cancel_read(s->wl_dpy);
    }
}

static inline void sb_sh_flush_pending_blur(LinuxShell *s, bool drain_wl) {
    if (!s->focus.blur_pending) return;
    uint64_t now = sb_sh_mono_ns();
    if (now < s->focus.blur_due_ns) return;
    if (drain_wl && s->kind == GUI2_LINUX_SURFACE_WAYLAND) sb_sh_wl_drain_nonblock(s);
    if (sb_sh_focus_take_blur(&s->focus, now, s->daemon_mode, s->visible)) {
        sb_sh_push_ev(s, (HostEvent){ .kind = GUI2_EV_BLUR, .t_ns = now });
    }
}
