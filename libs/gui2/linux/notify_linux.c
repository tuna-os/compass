#define _POSIX_C_SOURCE 200809L
// Switchblade's Linux notification seam: one detached desktop notification per finished timer, no
// shell. Prefers `notify-send`, falling back to `busctl --user call` or `gdbus call` against
// `org.freedesktop.Notifications` when `libnotify` is absent, and returns 0 when no tool exists.
// Titles and bodies are copied into fixed buffers with control bytes folded to spaces so a label
// can never inject an argument or a line break into the desktop notification.
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include "gui2_linux.h"

#define NOTIFY_TITLE_CAP    128u
#define NOTIFY_BODY_CAP     544u
#define NOTIFY_BODY_ESC_CAP (NOTIFY_BODY_CAP * 5u)

typedef enum {
    NOTIFY_BACKEND_NONE   = 0,
    NOTIFY_BACKEND_SEND   = 1,
    NOTIFY_BACKEND_BUSCTL = 2,
    NOTIFY_BACKEND_GDBUS  = 3,
} NotifyBackend;

static NotifyBackend notify_pick_backend(void) {
    if (gui2_linux_has_cmd("notify-send")) return NOTIFY_BACKEND_SEND;
    if (gui2_linux_has_cmd("busctl")) return NOTIFY_BACKEND_BUSCTL;
    if (gui2_linux_has_cmd("gdbus")) return NOTIFY_BACKEND_GDBUS;
    return NOTIFY_BACKEND_NONE;
}

/// Copy `len` bytes of `src` into `dst` as one NUL-terminated argument: control bytes and line breaks
/// become spaces, and a cut lands on a UTF-8 code-point boundary.
static void notify_sanitize(const uint8_t *src, uint64_t len, char *dst, size_t cap) {
    if (!dst || cap == 0) return;
    dst[0] = '\0';
    if (!src || len == 0) return;
    size_t n = gui2_linux_utf8_floor(src, (size_t)len, cap - 1u);
    for (size_t i = 0; i < n; i++) {
        uint8_t c = src[i];
        dst[i] = (c < 0x20u || c == 0x7Fu) ? ' ' : (char)c;
    }
    dst[n] = '\0';
}

/// Escape XML/Pango markup metacharacters in a notification body so daemons implementing
/// freedesktop `body-markup` (dunst, GNOME, KDE, mako) render `&`, `<`, and `>` literally.
/// Summary/title stays plain text per the Desktop Notifications Specification.
static void notify_escape_markup(const char *src, char *dst, size_t cap) {
    if (!dst || cap == 0u) return;
    size_t o = 0u;
    if (src) {
        for (size_t i = 0u; src[i] != '\0'; i++) {
            const char *rep = NULL;
            size_t rlen = 0u;
            if (src[i] == '&')      { rep = "&amp;"; rlen = 5u; }
            else if (src[i] == '<') { rep = "&lt;";  rlen = 4u; }
            else if (src[i] == '>') { rep = "&gt;";  rlen = 4u; }
            if (rep) {
                if (o + rlen >= cap) break;
                for (size_t k = 0u; k < rlen; k++) dst[o++] = rep[k];
            } else {
                if (o + 1u >= cap) break;
                dst[o++] = src[i];
            }
        }
    }
    dst[o] = '\0';
}

/// Quote a sanitized UTF-8 string as a GVariant double-quoted string literal so `gdbus call`
/// never misparses a leading quote, backslash, or hyphen.
static bool notify_gvariant_quote(const char *src, char *dst, size_t cap) {
    if (!src || !dst || cap < 3u) return false;
    size_t o = 0;
    dst[o++] = '"';
    for (size_t i = 0; src[i] != '\0'; i++) {
        char c = src[i];
        if (c == '"' || c == '\\') {
            if (o + 3u >= cap) return false;
            dst[o++] = '\\';
        } else if (o + 2u >= cap) {
            return false;
        }
        dst[o++] = c;
    }
    dst[o++] = '"';
    dst[o] = '\0';
    return true;
}

/// 1 when Switchblade can post desktop notifications: Linux has no system permission prompt, so
/// this reports whether the session is non-headless and a notification client is installed.
uint64_t switchblade_mac_notify_ask(uint64_t host) {
    if (gui2_linux_shell_is_headless(host)) return 0u;
    return notify_pick_backend() != NOTIFY_BACKEND_NONE ? 1u : 0u;
}

/// Post one desktop notification for a finished timer; 0 when headless, text is unusable, or no
/// notification client (`notify-send`, `busctl`, or `gdbus`) is available.
uint64_t switchblade_mac_notify(uint64_t host, const uint8_t *title, uint64_t title_len, const uint8_t *body, uint64_t body_len) {
    if (gui2_linux_shell_is_headless(host) || !title || title_len == 0u || title_len > 96u || body_len > 512u) return 0u;
    char title_buf[NOTIFY_TITLE_CAP];
    char body_raw[NOTIFY_BODY_CAP];
    char body_buf[NOTIFY_BODY_ESC_CAP];
    notify_sanitize(title, title_len, title_buf, sizeof(title_buf));
    notify_sanitize(body, body_len, body_raw, sizeof(body_raw));
    notify_escape_markup(body_raw, body_buf, sizeof(body_buf));
    if (title_buf[0] == '\0') return 0u;

    NotifyBackend be = notify_pick_backend();
    if (be == NOTIFY_BACKEND_SEND) {
        char *argv[] = {
            (char *)"notify-send",
            (char *)"--app-name=Compass",
            (char *)"-h",
            (char *)"string:sound-name:complete",
            (char *)"--",
            title_buf,
            body_buf,
            NULL,
        };
        return gui2_linux_spawn_detached(argv) ? 1u : 0u;
    }
    if (be == NOTIFY_BACKEND_BUSCTL) {
        char *argv[] = {
            (char *)"busctl",
            (char *)"--user",
            (char *)"call",
            (char *)"--",
            (char *)"org.freedesktop.Notifications",
            (char *)"/org/freedesktop/Notifications",
            (char *)"org.freedesktop.Notifications",
            (char *)"Notify",
            (char *)"susssasa{sv}i",
            (char *)"Compass",
            (char *)"0",
            (char *)"",
            title_buf,
            body_buf,
            (char *)"0",
            (char *)"1",
            (char *)"sound-name",
            (char *)"s",
            (char *)"complete",
            (char *)"-1",
            NULL,
        };
        return gui2_linux_spawn_detached(argv) ? 1u : 0u;
    }
    if (be == NOTIFY_BACKEND_GDBUS) {
        char q_title[NOTIFY_TITLE_CAP * 2u + 4u];
        char q_body[NOTIFY_BODY_ESC_CAP * 2u + 4u];
        if (!notify_gvariant_quote(title_buf, q_title, sizeof(q_title)) ||
            !notify_gvariant_quote(body_buf, q_body, sizeof(q_body))) {
            return 0u;
        }
        char *argv[] = {
            (char *)"gdbus",
            (char *)"call",
            (char *)"--session",
            (char *)"--dest",
            (char *)"org.freedesktop.Notifications",
            (char *)"--object-path",
            (char *)"/org/freedesktop/Notifications",
            (char *)"--method",
            (char *)"org.freedesktop.Notifications.Notify",
            (char *)"--",
            (char *)"\"Compass\"",
            (char *)"0",
            (char *)"\"\"",
            q_title,
            q_body,
            (char *)"[]",
            (char *)"{'sound-name': <'complete'>}",
            (char *)"-1",
            NULL,
        };
        return gui2_linux_spawn_detached(argv) ? 1u : 0u;
    }

    static bool warned_missing = false;
    if (!warned_missing) {
        warned_missing = true;
        fprintf(stderr, "switchblade: desktop notification skipped (install notify-send, busctl, or gdbus)\n");
    }
    return 0u;
}
