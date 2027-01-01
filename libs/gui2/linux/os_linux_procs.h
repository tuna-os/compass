// Helper predicates for Linux .desktop process matching (os_linux_procs.c):
// Chromium web-app (PWA) exclusion and launcher-script -> binary path aliases.
#pragma once

#include "os_linux_internal.h"

static inline void os_lin_copy_exe_tail(const char *exe, char *dst, size_t dst_sz) {
    if (!dst || dst_sz == 0u) return;
    if (!exe || !exe[0]) { dst[0] = '\0'; return; }
    size_t len = strlen(exe);
    if (len < dst_sz) memcpy(dst, exe, len + 1u);
    else memcpy(dst, exe + (len - (dst_sz - 1u)), dst_sz);
}

static inline bool os_lin_str_ends_with(const char *s, const char *suffix) {
    size_t sl = strlen(s), xl = strlen(suffix);
    return sl >= xl && memcmp(s + sl - xl, suffix, xl) == 0;
}

static inline bool os_lin_is_chromium_bin_name(const char *name) {
    if (!name || !name[0]) return false;
    if (strcasecmp(name, "chrome") == 0 || strcasecmp(name, "msedge") == 0) return true;
    static const char *const k_prefixes[] = {
        "chromium", "ungoogled-chromium", "google-chrome", "brave",
        "microsoft-edge", "vivaldi", "opera", "thorium-browser",
        "iridium", "cromite", "helium-browser", "yandex-browser",
        "slimjet", "sidekick-browser",
    };
    for (size_t i = 0; i < sizeof(k_prefixes) / sizeof(k_prefixes[0]); i++) {
        size_t pl = strlen(k_prefixes[i]);
        if (strncasecmp(name, k_prefixes[i], pl) == 0 &&
            (name[pl] == '\0' || name[pl] == '-')) {
            return true;
        }
    }
    return false;
}

static inline bool os_lin_is_chromium_flatpak_id(const char *id) {
    if (!id || !id[0]) return false;
    static const char *const k_ids[] = {
        "org.chromium.Chromium",
        "org.chromium.ChromiumDev",
        "com.google.Chrome",
        "com.google.ChromeDev",
        "com.brave.Browser",
        "com.microsoft.Edge",
        "com.microsoft.EdgeDev",
        "com.vivaldi.Vivaldi",
        "com.opera.Opera",
        "io.github.ungoogled_software.ungoogled_chromium",
        "ru.yandex.Browser",
    };
    for (size_t i = 0; i < sizeof(k_ids) / sizeof(k_ids[0]); i++) {
        if (strcasecmp(id, k_ids[i]) == 0) return true;
    }
    const char *dot = strrchr(id, '.');
    return dot && os_lin_is_chromium_bin_name(dot + 1);
}

static inline bool os_lin_is_crx_app_id(const char *val) {
    for (size_t i = 0; i < 32u; i++) {
        if (val[i] < 'a' || val[i] > 'p') return false;
    }
    return val[32] == '\0';
}

static inline bool os_lin_is_webapp_url(const char *val) {
    return strncasecmp(val, "https://", 8) == 0 ||
           strncasecmp(val, "http://", 7) == 0 ||
           strncasecmp(val, "file://", 7) == 0 ||
           strncasecmp(val, "data:", 5) == 0;
}

// Chromium web apps (--app-id= / --app=) share the main browser process, so matching or
// signaling them by binary/sandbox ID would mark closed PWAs as running and close every
// unrelated browser window on Quit, Force Quit, or Restart.
static inline bool os_lin_is_chromium_webapp_argv(const char *target, bool is_flatpak_id,
                                                  char *const *argv, size_t argc, size_t start) {
    bool is_chromium = is_flatpak_id ? os_lin_is_chromium_flatpak_id(target)
                                     : os_lin_is_chromium_bin_name(target);
    for (size_t j = start; j < argc; j++) {
        const char *a = argv[j];
        if (!a) continue;
        if (strcmp(a, "--") == 0) break;
        if (strncmp(a, "--app-id=", 9) == 0) {
            const char *val = a + 9;
            if (val[0] && (is_chromium || os_lin_is_crx_app_id(val))) return true;
        } else if (strncmp(a, "--app=", 6) == 0) {
            const char *val = a + 6;
            if (val[0] && (is_chromium || os_lin_is_webapp_url(val))) return true;
        }
    }
    return false;
}

static inline bool os_lin_is_libreoffice_launcher(const char *bin) {
    static const char *const k_lo[] = {
        "libreoffice", "soffice", "lowriter", "localc",
        "loimpress", "lodraw", "lomath", "lobase",
    };
    for (size_t i = 0; i < sizeof(k_lo) / sizeof(k_lo[0]); i++) {
        if (strcmp(bin, k_lo[i]) == 0) return true;
    }
    if (strncmp(bin, "libreoffice", 11) == 0 && isdigit((unsigned char)bin[11])) {
        for (const char *p = bin + 11; *p; p++) {
            if (!isdigit((unsigned char)*p) && *p != '.') return false;
        }
        return true;
    }
    return false;
}

static inline bool os_lin_exe_is_libreoffice_soffice(const char *exe_path) {
    static const char k_suf[] = "/program/soffice.bin";
    size_t sl = strlen(exe_path), xl = sizeof(k_suf) - 1u;
    if (sl <= xl || memcmp(exe_path + sl - xl, k_suf, xl) != 0) return false;
    size_t dir_end = sl - xl;
    size_t dir_start = dir_end;
    while (dir_start > 0u && exe_path[dir_start - 1u] != '/') dir_start--;
    if (dir_start == 0u) return false;
    size_t clen = dir_end - dir_start;
    const char *comp = exe_path + dir_start;
    if (clen < 11u || memcmp(comp, "libreoffice", 11u) != 0) return false;
    if (clen == 11u) return true;
    unsigned char next = (unsigned char)comp[11];
    return isdigit(next) || next == '.' || next == '-';
}

// Matches desktop launcher scripts whose long-lived binary has a different basename.
// Uses /proc/<pid>/exe path suffixes (never bare "chrome") so Google Chrome does not
// match other Chromium-based browsers or other Chrome release channels.
static inline bool os_lin_proc_matches_launcher_alias(const OsLinProcName *proc, const char *bin) {
    if (!proc || !bin || !bin[0] || proc->flatpak_id[0] || proc->snap_pkg[0]) return false;
    static const struct { const char *bin; const char *exe_suffix; } k_chrome[] = {
        { "google-chrome",          "/google/chrome/chrome" },
        { "google-chrome-stable",   "/google/chrome/chrome" },
        { "google-chrome-beta",     "/google/chrome-beta/chrome" },
        { "google-chrome-unstable", "/google/chrome-unstable/chrome" },
        { "google-chrome-canary",   "/google/chrome-canary/chrome" },
    };
    for (size_t i = 0; i < sizeof(k_chrome) / sizeof(k_chrome[0]); i++) {
        if (strcmp(bin, k_chrome[i].bin) == 0) {
            return proc->exe_path[0] && os_lin_str_ends_with(proc->exe_path, k_chrome[i].exe_suffix);
        }
    }
    if (os_lin_is_libreoffice_launcher(bin)) {
        if (proc->exe_path[0]) return os_lin_exe_is_libreoffice_soffice(proc->exe_path);
        return strcmp(proc->comm, "soffice.bin") == 0;
    }
    return false;
}

#ifndef OS_LIN_RESTART_WAIT_MS
#define OS_LIN_RESTART_WAIT_MS 60000u
#endif
#ifndef OS_LIN_RESTART_FAST_MS
#define OS_LIN_RESTART_FAST_MS 4000u
#endif

// Report a restart that stopped waiting for the app to quit (no shell, no sound hint).
static inline void os_lin_restart_notify_timeout(const char *spec) {
    if (!spec || !spec[0]) return;
    const char *sl = strrchr(spec, '/');
    const char *base = sl ? (sl + 1) : spec;
    size_t len = strlen(base);
    if (len > 8u && strcmp(base + len - 8u, ".desktop") == 0) len -= 8u;
    char name[128];
    size_t n = gui2_linux_utf8_floor((const uint8_t *)base, len, sizeof(name) - 1u);
    for (size_t i = 0; i < n; i++) {
        unsigned char c = (unsigned char)base[i];
        name[i] = (c < 0x20u || c == 0x7Fu) ? ' ' : (char)c;
    }
    name[n] = '\0';
    if (!name[0]) snprintf(name, sizeof(name), "App");
    char body[192];
    snprintf(body, sizeof(body), "%s is still running", name);
    fprintf(stderr, "switchblade: restart timed out: %s\n", body);
    if (!gui2_linux_has_cmd("notify-send")) return;
    char *argv[] = {
        (char *)"notify-send",
        (char *)"--app-name=Compass",
        (char *)"--",
        (char *)"Restart timed out",
        body,
        NULL,
    };
    (void)gui2_linux_spawn_detached(argv);
}
