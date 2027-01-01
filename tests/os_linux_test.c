// Focused unit + optional Xvfb integration tests for Linux clipboard, active-app provenance,
// notifications, Screen OCR, and self-updater /opt replaceability (#86-#91).
//
// Unit tests (no display required):
//   clang -std=c11 -O2 -Wall -Wextra -Werror -DSB_UPD_OPT_PREFIX='"/tmp/sb-opt-test/"' \
//     -Ilibs/gui2/linux -Ilibs/ui/mac -Ilibs/switchblade_host/mac \
//     tests/os_linux_test.c libs/gui2/linux/os_linux.c libs/gui2/linux/os_linux_clip.c \
//     libs/gui2/linux/os_linux_apps.c libs/gui2/linux/os_linux_wm.c libs/gui2/linux/notify_linux.c \
//     libs/gui2/linux/os_linux_scripts_tools.c libs/gui2/linux/os_linux_updater_verify.c \
//     $(pkg-config --cflags --libs xcb wayland-client) -lpthread -o .build/os_linux_test && .build/os_linux_test
//
// Live X11 tests (requires Xvfb and xclip; run under a fresh Xvfb DISPLAY):
//   .build/os_linux_test --x11
#define _GNU_SOURCE
#include "os_linux_internal.h"
#include "os_linux_updater_internal.h"
#include "os_linux_ocr.h"
#include <assert.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <xcb/xcb.h>

static bool            g_headless = false;
static pthread_mutex_t g_ev_mu = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t  g_ev_cv = PTHREAD_COND_INITIALIZER;
static int             g_ocr_ready = 0;
static int             g_color_events;
static int32_t         g_color_menu;
static int32_t         g_color_val;

// Minimal stubs for shell/http symbols referenced by os_linux*.c.
bool gui2_linux_shell_is_headless(uint64_t host) { (void)host; return g_headless; }
uint64_t gui2_linux_shell_set_panel_height(uint64_t host, uint64_t h_pt, bool sync_tx) { (void)host; (void)h_pt; (void)sync_tx; return 1uLL; }
void gui2_linux_shell_post_menu(uint64_t host, int32_t menu_id, int32_t val) {
    (void)host;
    if (menu_id == GUI2_MENU_SCREEN_OCR_READY) {
        pthread_mutex_lock(&g_ev_mu);
        g_ocr_ready++;
        pthread_cond_signal(&g_ev_cv);
        pthread_mutex_unlock(&g_ev_mu);
    } else if (menu_id == GUI2_MENU_COLOR_PICKED || menu_id == GUI2_MENU_COLOR_CANCELLED) {
        pthread_mutex_lock(&g_ev_mu);
        g_color_menu = menu_id;
        g_color_val = val;
        g_color_events++;
        pthread_cond_signal(&g_ev_cv);
        pthread_mutex_unlock(&g_ev_mu);
    }
}
void switchblade_http_shutdown(uint64_t host) { (void)host; }
bool gui2_linux_find_desktop_icon(const char *p, char *o, uint64_t s) { (void)p; (void)o; (void)s; return false; }
void os_lin_parse_exec_target(const char *e, const char *w, OsLinAppTarget *o) { (void)e; (void)w; (void)o; }
size_t os_lin_collect_running_procs(const char *r, uid_t u, pid_t s, OsLinProcName *o, size_t c) { (void)r; (void)u; (void)s; (void)o; (void)c; return 0; }
bool os_lin_any_proc_matches_target(const OsLinProcName *p, size_t n, const OsLinAppTarget *t) { (void)p; (void)n; (void)t; return false; }

static void die(const char *msg) {
    fprintf(stderr, "FAIL: %s\n", msg);
    exit(1);
}

#define CHECK(cond) do { \
    if (!(cond)) { \
        fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond); \
        exit(1); \
    } \
} while (0)

static void write_file(const char *path, const char *body, mode_t mode) {
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    CHECK(fd >= 0);
    size_t len = strlen(body);
    CHECK(write(fd, body, len) == (ssize_t)len);
    CHECK(fchmod(fd, mode) == 0);
    close(fd);
}

static void write_script(const char *dir, const char *name, const char *body) {
    char p[512];
    snprintf(p, sizeof(p), "%s/%s", dir, name);
    write_file(p, body, 0755);
}

static size_t read_file_str(const char *path, char *buf, size_t cap) {
    buf[0] = '\0';
    int fd = open(path, O_RDONLY);
    if (fd < 0) return 0;
    ssize_t n = read(fd, buf, cap - 1u);
    close(fd);
    if (n <= 0) return 0;
    buf[n] = '\0';
    return (size_t)n;
}

static bool wait_for_file(const char *path, int timeout_ms) {
    for (int i = 0; i < timeout_ms / 10; i++) {
        struct stat st;
        if (stat(path, &st) == 0 && st.st_size > 0) return true;
        struct timespec ts = { .tv_sec = 0, .tv_nsec = 10000000L };
        nanosleep(&ts, NULL);
    }
    return false;
}

static void write_fake_png(const char *path, size_t total_bytes, uint32_t w, uint32_t h) {
    CHECK(total_bytes >= 24u);
    uint8_t *buf = (uint8_t *)calloc(1, total_bytes);
    CHECK(buf != NULL);
    buf[0] = 0x89u; buf[1] = 'P'; buf[2] = 'N'; buf[3] = 'G';
    buf[4] = 0x0Du; buf[5] = 0x0Au; buf[6] = 0x1Au; buf[7] = 0x0Au;
    buf[16] = (uint8_t)(w >> 24); buf[17] = (uint8_t)(w >> 16);
    buf[18] = (uint8_t)(w >> 8);  buf[19] = (uint8_t)w;
    buf[20] = (uint8_t)(h >> 24); buf[21] = (uint8_t)(h >> 16);
    buf[22] = (uint8_t)(h >> 8);  buf[23] = (uint8_t)h;
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0600);
    CHECK(fd >= 0);
    size_t off = 0;
    while (off < total_bytes) {
        ssize_t r = write(fd, buf + off, total_bytes - off);
        CHECK(r > 0);
        off += (size_t)r;
    }
    close(fd);
    free(buf);
}

static void clear_dir_files(const char *dir) {
    DIR *d = opendir(dir);
    if (!d) return;
    struct dirent *de;
    while ((de = readdir(d)) != NULL) {
        if (strcmp(de->d_name, ".") == 0 || strcmp(de->d_name, "..") == 0) continue;
        char p[512];
        snprintf(p, sizeof(p), "%s/%s", dir, de->d_name);
        unlink(p);
    }
    closedir(d);
}

static void sleep_ms(int ms) {
    struct timespec ts = { .tv_sec = ms / 1000, .tv_nsec = (long)(ms % 1000) * 1000000L };
    nanosleep(&ts, NULL);
}

// ---- #89: Notifications ----
static void test_notify(const char *root) {
    char bin[256], logp[256], script[512], out[2048];
    snprintf(bin, sizeof(bin), "%s/nbin", root);
    snprintf(logp, sizeof(logp), "%s/notify.log", root);
    CHECK(mkdir(bin, 0700) == 0);
    setenv("PATH", bin, 1);

    // No backend installed -> honest 0.
    g_headless = false;
    CHECK(switchblade_mac_notify_ask(1) == 0u);
    CHECK(switchblade_mac_notify(1, (const uint8_t *)"Timer", 5, (const uint8_t *)"Done", 4) == 0u);

    // gdbus-only fallback with quotes, backslash, and leading hyphen.
    snprintf(script, sizeof(script), "#!/bin/sh\nprintf '%%s\\n' \"$0\" \"$@\" > '%s'\n", logp);
    write_script(bin, "gdbus", script);
    CHECK(switchblade_mac_notify_ask(1) == 1u);
    const char *t = "-Timer \"1\"";
    const char *b = "a\\b done";
    CHECK(switchblade_mac_notify(1, (const uint8_t *)t, strlen(t), (const uint8_t *)b, strlen(b)) == 1u);
    CHECK(wait_for_file(logp, 1000));
    read_file_str(logp, out, sizeof(out));
    CHECK(strstr(out, "org.freedesktop.Notifications.Notify") != NULL);
    CHECK(strstr(out, "\"-Timer \\\"1\\\"\"") != NULL);
    CHECK(strstr(out, "\"a\\\\b done\"") != NULL);
    unlink(logp);

    // busctl preferred over gdbus when notify-send is absent.
    write_script(bin, "busctl", script);
    CHECK(switchblade_mac_notify(1, (const uint8_t *)"Timer", 5, (const uint8_t *)"Tea", 3) == 1u);
    CHECK(wait_for_file(logp, 1000));
    read_file_str(logp, out, sizeof(out));
    CHECK(strstr(out, "/busctl\n") != NULL);
    CHECK(strstr(out, "susssasa{sv}i") != NULL);
    CHECK(strstr(out, "\n--\n") != NULL);
    CHECK(strstr(out, "\n-1\n") != NULL);
    unlink(logp);

    // notify-send preferred when installed.
    write_script(bin, "notify-send", script);
    CHECK(switchblade_mac_notify(1, (const uint8_t *)"Timer", 5, (const uint8_t *)"Tea", 3) == 1u);
    CHECK(wait_for_file(logp, 1000));
    read_file_str(logp, out, sizeof(out));
    CHECK(strstr(out, "/notify-send\n") != NULL);
    CHECK(strstr(out, "--app-name=Compass") != NULL);
    unlink(logp);

    // #1379: body escapes XML/Pango markup (&, <, >) while title stays plain text.
    const char *mt = "AT&T <1>";
    const char *mb = "fix <title> tag & check a<b and b>c";
    CHECK(switchblade_mac_notify(1, (const uint8_t *)mt, strlen(mt), (const uint8_t *)mb, strlen(mb)) == 1u);
    CHECK(wait_for_file(logp, 1000));
    read_file_str(logp, out, sizeof(out));
    CHECK(strstr(out, "\nAT&T <1>\n") != NULL);
    CHECK(strstr(out, "\nfix &lt;title&gt; tag &amp; check a&lt;b and b&gt;c\n") != NULL);
    unlink(logp);

    // Headless declines.
    g_headless = true;
    CHECK(switchblade_mac_notify_ask(1) == 0u);
    CHECK(switchblade_mac_notify(1, (const uint8_t *)"Timer", 5, (const uint8_t *)"Tea", 3) == 0u);
    g_headless = false;
    printf("PASS test_notify\n");
}

// ---- #90: Wayland concealed secret ----
static void test_wayland_secret(const char *root) {
    char bin[256], logp[256], script[512], out[1024];
    snprintf(bin, sizeof(bin), "%s/wbin", root);
    snprintf(logp, sizeof(logp), "%s/wl.log", root);
    CHECK(mkdir(bin, 0700) == 0);
    setenv("PATH", bin, 1);
    setenv("WAYLAND_DISPLAY", "wayland-0", 1);
    unsetenv("DISPLAY");

    // Missing wl-copy -> fail closed.
    CHECK(switchblade_mac_clipboard_set_secret((const uint8_t *)"pw", 2) == 0u);

    // Older wl-copy without --sensitive -> fail closed, never writes secret.
    snprintf(script, sizeof(script),
             "#!/bin/sh\nif [ \"$1\" = \"--help\" ]; then echo 'Usage: wl-copy [--type TYPE]'; exit 0; fi\n"
             "echo LEAK > '%s'\n", logp);
    write_script(bin, "wl-copy", script);
    CHECK(switchblade_mac_clipboard_set_secret((const uint8_t *)"pw", 2) == 0u);
    sleep_ms(50);
    CHECK(access(logp, F_OK) != 0);

    // wl-copy 2.3+ with --sensitive -> passes --sensitive and feeds secret on stdin.
    snprintf(script, sizeof(script),
             "#!/bin/sh\nif [ \"$1\" = \"--help\" ]; then echo '  --sensitive  mark sensitive'; exit 0; fi\n"
             "{ printf 'ARGS:%%s\\nDATA:' \"$*\"; /bin/cat; } > '%s'\n", logp);
    write_script(bin, "wl-copy", script);
    CHECK(switchblade_mac_clipboard_set_secret((const uint8_t *)"top-secret!", 11) == 1u);
    CHECK(wait_for_file(logp, 1000));
    read_file_str(logp, out, sizeof(out));
    CHECK(strcmp(out, "ARGS:--sensitive --type text/plain;charset=utf-8\nDATA:top-secret!") == 0);
    unlink(logp);
    printf("PASS test_wayland_secret\n");
}

// ---- #88: Clipboard image cap (16 MiB) ----
static void test_clip_image_cap(const char *root) {
    char bin[256], imgs[256], p5[256], p16[256], pbig[256], cnt[256], script[768];
    snprintf(bin, sizeof(bin), "%s/ibin", root);
    snprintf(imgs, sizeof(imgs), "%s/imgs", root);
    snprintf(p5, sizeof(p5), "%s/img5.png", root);
    snprintf(p16, sizeof(p16), "%s/img16.png", root);
    snprintf(pbig, sizeof(pbig), "%s/imgbig.png", root);
    snprintf(cnt, sizeof(cnt), "%s/paste.cnt", root);
    CHECK(mkdir(bin, 0700) == 0);
    CHECK(mkdir(imgs, 0700) == 0);

    const size_t sz5 = 5u * 1024u * 1024u;
    const size_t sz16 = 16u * 1024u * 1024u;
    const size_t szbig = sz16 + 16u;
    write_fake_png(p5, sz5, 2560, 1440);
    write_fake_png(p16, sz16, 3840, 2160);
    write_fake_png(pbig, szbig, 4000, 3000);

    snprintf(script, sizeof(script),
             "#!/bin/sh\n"
             "if [ \"$1\" = \"--list-types\" ]; then echo image/png; exit 0; fi\n"
             "printf x >> '%s'\n"
             "exec /bin/cat \"$SB_TEST_PNG\"\n", cnt);
    write_script(bin, "wl-paste", script);
    setenv("PATH", bin, 1);
    setenv("WAYLAND_DISPLAY", "wayland-0", 1);
    unsetenv("DISPLAY");
    unsetenv("HYPRLAND_INSTANCE_SIGNATURE");
    unsetenv("SWAYSOCK");

    uint8_t out[1024];
    // 5 MiB PNG (> old 4 MiB cap) is captured.
    setenv("SB_TEST_PNG", p5, 1);
    sleep_ms(140);
    uint64_t n = switchblade_mac_clipboard_poll_image(1, (const uint8_t *)imgs, strlen(imgs), out, sizeof(out));
    CHECK(n > 0);
    out[n] = '\0';
    CHECK(strstr((char *)out, "\t2560\t1440\t5242880") != NULL);

    // Exact 16 MiB PNG is captured (no off-by-one cap_full kill).
    setenv("SB_TEST_PNG", p16, 1);
    sleep_ms(140);
    n = switchblade_mac_clipboard_poll_image(1, (const uint8_t *)imgs, strlen(imgs), out, sizeof(out));
    CHECK(n > 0);
    out[n] = '\0';
    CHECK(strstr((char *)out, "\t3840\t2160\t16777216") != NULL);

    // >16 MiB PNG is rejected and triggers backoff so the next poll doesn't re-read it.
    unlink(cnt);
    setenv("SB_TEST_PNG", pbig, 1);
    sleep_ms(140);
    CHECK(switchblade_mac_clipboard_poll_image(1, (const uint8_t *)imgs, strlen(imgs), out, sizeof(out)) == 0);
    CHECK(switchblade_mac_clipboard_poll_image(1, (const uint8_t *)imgs, strlen(imgs), out, sizeof(out)) == 0);
    char cbuf[16];
    CHECK(read_file_str(cnt, cbuf, sizeof(cbuf)) == 1u);

    // Startup sync seeds >4 MiB PNG hash so it is skipped on subsequent poll.
    // Clear backoff by briefly reporting no PNG.
    write_script(bin, "wl-paste", "#!/bin/sh\necho text/plain\n");
    sleep_ms(140);
    CHECK(switchblade_mac_clipboard_poll_image(1, (const uint8_t *)imgs, strlen(imgs), out, sizeof(out)) == 0);
    write_script(bin, "wl-paste", script);
    setenv("SB_TEST_PNG", p5, 1);
    sleep_ms(140);
    CHECK(switchblade_mac_clipboard_sync(1) == 1);
    CHECK(switchblade_mac_clipboard_poll_image(1, (const uint8_t *)imgs, strlen(imgs), out, sizeof(out)) == 0);

    unsetenv("SB_TEST_PNG");
    printf("PASS test_clip_image_cap\n");
}

// ---- #86: Active app IPC (Hyprland / Sway / unsupported Wayland) ----
typedef struct {
    int         lfd;
    bool        is_sway;
    const char *reply;
} MockIpcArg;

static void *mock_ipc_thread(void *arg) {
    MockIpcArg *m = (MockIpcArg *)arg;
    int cfd = accept(m->lfd, NULL, NULL);
    if (cfd >= 0) {
        char req[256];
        ssize_t ig = read(cfd, req, sizeof(req));
        (void)ig;
        uint32_t len = (uint32_t)strlen(m->reply);
        if (m->is_sway) {
            uint8_t hdr[14];
            uint32_t type = 4u;
            memcpy(hdr, "i3-ipc", 6);
            memcpy(hdr + 6, &len, 4);
            memcpy(hdr + 10, &type, 4);
            ig = write(cfd, hdr, sizeof(hdr));
            (void)ig;
        }
        ig = write(cfd, m->reply, len);
        (void)ig;
        close(cfd);
    }
    close(m->lfd);
    return NULL;
}

static int bind_unix(const char *path) {
    unlink(path);
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    CHECK(fd >= 0);
    struct sockaddr_un sa;
    memset(&sa, 0, sizeof(sa));
    sa.sun_family = AF_UNIX;
    CHECK(strlen(path) < sizeof(sa.sun_path));
    strcpy(sa.sun_path, path);
    CHECK(bind(fd, (struct sockaddr *)&sa, sizeof(sa)) == 0);
    CHECK(listen(fd, 1) == 0);
    return fd;
}

static void test_active_app_wayland(const char *root) {
    char id[128], name[128];

    // Unsupported Wayland compositor returns false even when XWayland DISPLAY is set.
    setenv("WAYLAND_DISPLAY", "wayland-0", 1);
    setenv("DISPLAY", ":99", 1);
    unsetenv("HYPRLAND_INSTANCE_SIGNATURE");
    unsetenv("SWAYSOCK");
    CHECK(!os_lin_active_app(id, sizeof(id), name, sizeof(name)));

    // Hyprland j/activewindow (with spoofed "class" inside "title").
    char hdir[256], hsock[256];
    snprintf(hdir, sizeof(hdir), "%s/hypr", root);
    CHECK(mkdir(hdir, 0700) == 0);
    snprintf(hdir, sizeof(hdir), "%s/hypr/sig1", root);
    CHECK(mkdir(hdir, 0700) == 0);
    snprintf(hsock, sizeof(hsock), "%s/.socket.sock", hdir);
    setenv("XDG_RUNTIME_DIR", root, 1);
    setenv("HYPRLAND_INSTANCE_SIGNATURE", "sig1", 1);
    MockIpcArg ha = {
        .lfd = bind_unix(hsock),
        .is_sway = false,
        .reply = "{\"title\":\"fake \\\"class\\\":\\\"evil\\\"\",\"initialClass\":\"org.keepassxc.KeePassXC\",\"class\":\"KeePassXC\"}",
    };
    pthread_t th;
    CHECK(pthread_create(&th, NULL, mock_ipc_thread, &ha) == 0);
    CHECK(os_lin_active_app(id, sizeof(id), name, sizeof(name)));
    pthread_join(th, NULL);
    CHECK(strcmp(id, "org.keepassxc.KeePassXC") == 0);
    CHECK(strcmp(name, "KeePassXC") == 0);

    // Also verify clipboard_poll captures source for switchblade_mac_clipboard_source.
    char bin[256];
    snprintf(bin, sizeof(bin), "%s/sbin", root);
    CHECK(mkdir(bin, 0700) == 0);
    write_script(bin, "wl-paste",
                 "#!/bin/sh\nif [ \"$1\" = \"--list-types\" ]; then echo text/plain; else printf 'hello-src'; fi\n");
    setenv("PATH", bin, 1);
    ha.lfd = bind_unix(hsock);
    CHECK(pthread_create(&th, NULL, mock_ipc_thread, &ha) == 0);
    sleep_ms(140);
    uint8_t cbuf[128], sbuf[256];
    CHECK(switchblade_mac_clipboard_poll(1, cbuf, sizeof(cbuf)) == 9u);
    pthread_join(th, NULL);
    uint64_t sn = switchblade_mac_clipboard_source(1, sbuf, sizeof(sbuf));
    CHECK(sn > 0);
    sbuf[sn] = '\0';
    CHECK(strcmp((char *)sbuf, "org.keepassxc.KeePassXC\tKeePassXC") == 0);
    unsetenv("HYPRLAND_INSTANCE_SIGNATURE");

    // Sway GET_TREE: Wayland native app_id (ignoring spoofed "focused":true in name).
    char ssock[256];
    snprintf(ssock, sizeof(ssock), "%s/sway.sock", root);
    setenv("SWAYSOCK", ssock, 1);
    MockIpcArg sa1 = {
        .lfd = bind_unix(ssock),
        .is_sway = true,
        .reply = "{\"focused\":false,\"nodes\":["
                 "{\"name\":\"\\\"focused\\\":true\",\"focused\":false,\"app_id\":\"wrong\"},"
                 "{\"focused\":true,\"app_id\":\"kitty\"}"
                 "]}",
    };
    CHECK(pthread_create(&th, NULL, mock_ipc_thread, &sa1) == 0);
    CHECK(os_lin_active_app(id, sizeof(id), name, sizeof(name)));
    pthread_join(th, NULL);
    CHECK(strcmp(id, "kitty") == 0 && strcmp(name, "kitty") == 0);

    // Sway GET_TREE: XWayland window_properties when app_id is null.
    MockIpcArg sa2 = {
        .lfd = bind_unix(ssock),
        .is_sway = true,
        .reply = "{\"focused\":false,\"floating_nodes\":["
                 "{\"focused\":true,\"app_id\":null,\"window_properties\":{\"instance\":\"Navigator\",\"class\":\"firefox\"}}"
                 "]}",
    };
    CHECK(pthread_create(&th, NULL, mock_ipc_thread, &sa2) == 0);
    CHECK(os_lin_active_app(id, sizeof(id), name, sizeof(name)));
    pthread_join(th, NULL);
    CHECK(strcmp(id, "Navigator") == 0 && strcmp(name, "firefox") == 0);
    unsetenv("SWAYSOCK");
    printf("PASS test_active_app_wayland\n");
}

// ---- #87: Screen OCR ----
static void run_ocr(char *out, size_t cap) {
    pthread_mutex_lock(&g_ev_mu);
    int before = g_ocr_ready;
    pthread_mutex_unlock(&g_ev_mu);
    CHECK(switchblade_mac_screen_ocr(1) == 1u);
    pthread_mutex_lock(&g_ev_mu);
    while (g_ocr_ready == before) pthread_cond_wait(&g_ev_cv, &g_ev_mu);
    pthread_mutex_unlock(&g_ev_mu);
    uint64_t n = switchblade_mac_screen_ocr_read(1, (uint8_t *)out, cap - 1u);
    out[n] = '\0';
}

static void test_screen_ocr(const char *root) {
    char bin[256], out[512];
    snprintf(bin, sizeof(bin), "%s/obin", root);
    CHECK(mkdir(bin, 0700) == 0);
    setenv("PATH", bin, 1);
    setenv("XDG_RUNTIME_DIR", root, 1);
    unsetenv("WAYLAND_DISPLAY");
    unsetenv("XDG_SESSION_TYPE");
    unsetenv("XDG_CURRENT_DESKTOP");
    setenv("DISPLAY", ":99", 1);

    // Missing tesseract -> actionable ERROR.
    run_ocr(out, sizeof(out));
    CHECK(strncmp(out, "ERROR\t", 6) == 0 && strstr(out, "tesseract") != NULL);

    // X11 missing capture tool -> actionable ERROR naming X11 tools.
    write_script(bin, "tesseract", "#!/bin/sh\necho 'Hello OCR'\n");
    run_ocr(out, sizeof(out));
    CHECK(strncmp(out, "ERROR\t", 6) == 0 && strstr(out, "maim") != NULL);

    // X11 with maim -> OK.
    write_script(bin, "maim", "#!/bin/sh\nprintf 'PNGDATA' > \"$2\"\n");
    run_ocr(out, sizeof(out));
    CHECK(strcmp(out, "OK\tHello OCR") == 0);

    // X11 maim cancelled -> CANCEL.
    write_script(bin, "maim", "#!/bin/sh\necho 'Selection was cancelled' >&2; exit 1\n");
    run_ocr(out, sizeof(out));
    CHECK(strcmp(out, "CANCEL\n") == 0);

    // Wayland with unsupported slurp (no fallback) -> ERROR, not CANCEL.
    clear_dir_files(bin);
    setenv("WAYLAND_DISPLAY", "wayland-0", 1);
    write_script(bin, "tesseract", "#!/bin/sh\necho 'KDE OCR'\n");
    write_script(bin, "slurp", "#!/bin/sh\necho \"compositor doesn't support zwlr_layer_shell_v1\" >&2; exit 1\n");
    write_script(bin, "grim", "#!/bin/sh\nexit 1\n");
    run_ocr(out, sizeof(out));
    CHECK(strncmp(out, "ERROR\t", 6) == 0);

    // Wayland KDE prefers spectacle over broken slurp -> OK.
    setenv("XDG_CURRENT_DESKTOP", "KDE", 1);
    write_script(bin, "spectacle", "#!/bin/sh\nprintf 'PNGDATA' > \"$5\"\n");
    run_ocr(out, sizeof(out));
    CHECK(strcmp(out, "OK\tKDE OCR") == 0);

    // Tesseract failure (e.g. missing traineddata) -> ERROR, not EMPTY.
    write_script(bin, "tesseract", "#!/bin/sh\necho 'Error opening data file' >&2; exit 1\n");
    run_ocr(out, sizeof(out));
    CHECK(strncmp(out, "ERROR\t", 6) == 0 && strstr(out, "Tesseract") != NULL);

    // #1377: installed Tesseract languages are passed via -l (skipping osd/equ/snum/_vert/script/*).
    char spec[OS_LIN_OCR_SPEC_CAP];
    const char *listing =
        "List of available languages in \"/usr/share/tessdata/\" (8):\n"
        "deu\neng\nequ\njpn\njpn_vert\nosd\nrus\nscript/Latin\nsnum\n";
    CHECK(os_lin_ocr_build_lang_spec(listing, "ru_RU.UTF-8", spec, sizeof(spec)));
    CHECK(strcmp(spec, "rus+eng+deu+jpn") == 0);
    CHECK(os_lin_ocr_build_lang_spec("List:\nrus\n", "C", spec, sizeof(spec)));
    CHECK(strcmp(spec, "rus") == 0);
    CHECK(!os_lin_ocr_build_lang_spec("List:\nosd\nHello OCR\n", "en_US", spec, sizeof(spec)));
    CHECK(os_lin_ocr_build_lang_spec("l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\neng\n", "C", spec, sizeof(spec)));
    CHECK(strcmp(spec, "eng+l1+l2+l3+l4+l5+l6+l7") == 0);

    setenv("LC_ALL", "ja_JP.UTF-8", 1);
    write_script(bin, "tesseract",
        "#!/bin/sh\n"
        "if [ \"$1\" = \"--list-langs\" ]; then printf 'List:\neng\njpn\nosd\nrus\n'; exit 0; fi\n"
        "printf 'LANG=%s:%s\\n' \"$3\" \"$4\"\n");
    run_ocr(out, sizeof(out));
    CHECK(strcmp(out, "OK\tLANG=-l:jpn+eng+rus") == 0);
    unsetenv("LC_ALL");

    unsetenv("XDG_CURRENT_DESKTOP");
    printf("PASS test_screen_ocr\n");
}

// ---- #91: Self-updater /opt replaceability ----
static void test_updater_opt(const char *root) {
    char err[256];
    unsetenv("APPIMAGE");
    CHECK(!sb_upd_check_exe_replaceable("/usr/bin/switchblade", err, sizeof(err)));
    CHECK(!sb_upd_check_exe_replaceable("/usr/lib/switchblade/switchblade", err, sizeof(err)));
    CHECK(!sb_upd_check_exe_replaceable("/nix/store/abc/bin/switchblade", err, sizeof(err)));

#ifdef SB_UPD_OPT_PREFIX
    if (geteuid() == 0) {
        printf("SKIP test_updater_opt (running as root)\n");
        return;
    }
    char opt_root[256];
    snprintf(opt_root, sizeof(opt_root), "%s", SB_UPD_OPT_PREFIX);
    size_t ol = strlen(opt_root);
    if (ol > 1 && opt_root[ol - 1] == '/') opt_root[ol - 1] = '\0';
    (void)sb_upd_rm_rf_nofollow(opt_root, 0);
    CHECK(mkdir(opt_root, 0755) == 0);

    char bin[256], dir[320], exe[384], direct[320], dbl[320], link_exe[384], link_dir[320], link_sub[384], dotdot[420];
    snprintf(bin, sizeof(bin), "%s/ubin", root);
    CHECK(mkdir(bin, 0700) == 0);
    setenv("PATH", bin, 1);

    snprintf(direct, sizeof(direct), "%s/switchblade", opt_root);
    write_file(direct, "bin", 0755);
    CHECK(!sb_upd_check_exe_replaceable(direct, err, sizeof(err)));
    snprintf(dbl, sizeof(dbl), "%s//switchblade", opt_root);
    CHECK(!sb_upd_check_exe_replaceable(dbl, err, sizeof(err)));

    snprintf(dir, sizeof(dir), "%s/switchblade-app", opt_root);
    CHECK(mkdir(dir, 0755) == 0);
    snprintf(exe, sizeof(exe), "%s/switchblade", dir);
    write_file(exe, "bin", 0755);

    // User-owned 0755 dir + 0755 binary -> allowed!
    CHECK(sb_upd_check_exe_replaceable(exe, err, sizeof(err)));

    // Group/world-writable parent dir -> rejected.
    CHECK(chmod(dir, 0775) == 0);
    CHECK(!sb_upd_check_exe_replaceable(exe, err, sizeof(err)));
    CHECK(chmod(dir, 0777) == 0);
    CHECK(!sb_upd_check_exe_replaceable(exe, err, sizeof(err)));
    CHECK(chmod(dir, 0755) == 0);

    // Group/world-writable binary -> rejected.
    CHECK(chmod(exe, 0775) == 0);
    CHECK(!sb_upd_check_exe_replaceable(exe, err, sizeof(err)));
    CHECK(chmod(exe, 0777) == 0);
    CHECK(!sb_upd_check_exe_replaceable(exe, err, sizeof(err)));
    CHECK(chmod(exe, 0755) == 0);

    // Symlinked binary -> rejected.
    snprintf(link_exe, sizeof(link_exe), "%s/link", dir);
    CHECK(symlink(exe, link_exe) == 0);
    CHECK(!sb_upd_check_exe_replaceable(link_exe, err, sizeof(err)));

    // Symlinked parent dir -> rejected.
    snprintf(link_dir, sizeof(link_dir), "%s/linkdir", opt_root);
    CHECK(symlink(dir, link_dir) == 0);
    snprintf(link_sub, sizeof(link_sub), "%s/switchblade", link_dir);
    CHECK(!sb_upd_check_exe_replaceable(link_sub, err, sizeof(err)));

    // Non-canonical .. segment -> rejected.
    snprintf(dotdot, sizeof(dotdot), "%s/../switchblade-app/switchblade", dir);
    CHECK(!sb_upd_check_exe_replaceable(dotdot, err, sizeof(err)));

    // Package-owned via dpkg-query -> rejected; unowned (exit 1) -> allowed.
    write_script(bin, "dpkg-query", "#!/bin/sh\nexit 0\n");
    CHECK(!sb_upd_check_exe_replaceable(exe, err, sizeof(err)));
    CHECK(strstr(err, "package manager") != NULL);
    write_script(bin, "dpkg-query", "#!/bin/sh\nexit 1\n");
    CHECK(sb_upd_check_exe_replaceable(exe, err, sizeof(err)));

    // Package-owned via rpm -> rejected.
    write_script(bin, "rpm", "#!/bin/sh\nexit 0\n");
    CHECK(!sb_upd_check_exe_replaceable(exe, err, sizeof(err)));
    CHECK(strstr(err, "package manager") != NULL);
    write_script(bin, "rpm", "#!/bin/sh\nexit 1\n");
    CHECK(sb_upd_check_exe_replaceable(exe, err, sizeof(err)));

    (void)sb_upd_rm_rf_nofollow(opt_root, 0);
#endif
    printf("PASS test_updater_opt\n");
}

// ---- Live X11 tests (under Xvfb) ----
static size_t run_xclip_out(const char *target, char *out, size_t cap) {
    char *argv[] = { (char *)"xclip", (char *)"-o", (char *)"-selection", (char *)"clipboard",
                     (char *)"-t", (char *)target, NULL };
    Gui2LinuxChildOpts opts = { .timeout_ms = 2000, .merge_stderr = false, .drain_to_eof = true };
    int code = 127;
    size_t n = gui2_linux_run_child(argv, &opts, out, cap, &code);
    CHECK(code == 0);
    return n;
}

static void test_x11_live(void) {
    const char *disp = getenv("DISPLAY");
    if (!disp || !disp[0]) die("DISPLAY not set for --x11");
    unsetenv("WAYLAND_DISPLAY");
    unsetenv("XDG_SESSION_TYPE");
    unsetenv("HYPRLAND_INSTANCE_SIGNATURE");
    unsetenv("SWAYSOCK");

    // #90: X11 concealed secret advertises x-kde-passwordManagerHint=secret + NSPasteboard markers.
    const char *pw1 = "s3cr3t-pw-123";
    CHECK(switchblade_mac_clipboard_set_secret((const uint8_t *)pw1, strlen(pw1)) == 1u);
    char buf[2048];
    run_xclip_out("TARGETS", buf, sizeof(buf));
    CHECK(strstr(buf, "x-kde-passwordManagerHint") != NULL);
    CHECK(strstr(buf, "org.nspasteboard.ConcealedType") != NULL);
    CHECK(strstr(buf, "org.nspasteboard.TransientType") != NULL);
    CHECK(strstr(buf, "org.nspasteboard.AutoGeneratedType") != NULL);
    CHECK(strstr(buf, "UTF8_STRING") != NULL);

    size_t hn = run_xclip_out("x-kde-passwordManagerHint", buf, sizeof(buf));
    CHECK(hn == 6u && memcmp(buf, "secret", 6) == 0);

    size_t pn = run_xclip_out("UTF8_STRING", buf, sizeof(buf));
    CHECK(pn == strlen(pw1) && memcmp(buf, pw1, pn) == 0);

    // Switchblade's own clipboard reader refuses to read the concealed secret.
    uint8_t rbuf[256];
    CHECK(switchblade_mac_read_clipboard(1, rbuf, sizeof(rbuf)) == 0u);

    // Replacing with a second secret cleanly hands off ownership.
    const char *pw2 = "second-secret-456";
    CHECK(switchblade_mac_clipboard_set_secret((const uint8_t *)pw2, strlen(pw2)) == 1u);
    pn = run_xclip_out("UTF8_STRING", buf, sizeof(buf));
    CHECK(pn == strlen(pw2) && memcmp(buf, pw2, pn) == 0);

    // #1380: X11 Copy File offers text/uri-list, x-special/gnome-copied-files, and x-special/mate-copied-files.
    char fdir[] = "/tmp/sb-x11-file-XXXXXX", fpath[256], want_uri[320], want_cp[320];
    CHECK(mkdtemp(fdir) != NULL);
    snprintf(fpath, sizeof(fpath), "%s/my report.pdf", fdir);
    write_file(fpath, "data", 0600);
    CHECK(switchblade_mac_write_clipboard_file(1, (const uint8_t *)fpath, strlen(fpath)) == 1u);
    run_xclip_out("TARGETS", buf, sizeof(buf));
    CHECK(strstr(buf, "text/uri-list") && strstr(buf, "x-special/gnome-copied-files") &&
          strstr(buf, "x-special/mate-copied-files"));
    snprintf(want_uri, sizeof(want_uri), "file://%s/my%%20report.pdf\r\n", fdir);
    snprintf(want_cp, sizeof(want_cp), "copy\nfile://%s/my%%20report.pdf", fdir);
    CHECK(run_xclip_out("text/uri-list", buf, sizeof(buf)) == strlen(want_uri) &&
          memcmp(buf, want_uri, strlen(want_uri)) == 0);
    CHECK(run_xclip_out("x-special/gnome-copied-files", buf, sizeof(buf)) == strlen(want_cp) &&
          memcmp(buf, want_cp, strlen(want_cp)) == 0);
    CHECK(run_xclip_out("x-special/mate-copied-files", buf, sizeof(buf)) == strlen(want_cp) &&
          memcmp(buf, want_cp, strlen(want_cp)) == 0);
    unlink(fpath);
    rmdir(fdir);

    // #86: X11 _NET_ACTIVE_WINDOW -> WM_CLASS.
    int scr_num = 0;
    xcb_connection_t *c = xcb_connect(NULL, &scr_num);
    CHECK(c && !xcb_connection_has_error(c));
    xcb_screen_iterator_t it = xcb_setup_roots_iterator(xcb_get_setup(c));
    for (int i = 0; i < scr_num && it.rem; i++) xcb_screen_next(&it);
    CHECK(it.rem > 0);
    xcb_window_t root = it.data->root;
    xcb_window_t win = xcb_generate_id(c);
    xcb_create_window(c, 0, win, root, 0, 0, 10, 10, 0,
                      XCB_WINDOW_CLASS_INPUT_OUTPUT, XCB_COPY_FROM_PARENT, 0, NULL);
    static const char kWmClass[] = "Navigator\0firefox";
    xcb_change_property(c, XCB_PROP_MODE_REPLACE, win, XCB_ATOM_WM_CLASS, XCB_ATOM_STRING,
                        8, (uint32_t)sizeof(kWmClass), kWmClass);
    xcb_intern_atom_reply_t *ar = xcb_intern_atom_reply(
        c, xcb_intern_atom(c, 0, 18, "_NET_ACTIVE_WINDOW"), NULL);
    CHECK(ar && ar->atom != XCB_ATOM_NONE);
    xcb_change_property(c, XCB_PROP_MODE_REPLACE, root, ar->atom, XCB_ATOM_WINDOW, 32, 1, &win);
    free(ar);
    xcb_flush(c);
    free(xcb_get_input_focus_reply(c, xcb_get_input_focus(c), NULL));

    char id[128], name[128];
    CHECK(os_lin_active_app(id, sizeof(id), name, sizeof(name)));
    CHECK(strcmp(id, "Navigator") == 0 && strcmp(name, "firefox") == 0);

    // #133: re-copying identical text on X11 is detected as a new selection, while leaving the
    // clipboard untouched returns 0, and Switchblade's own write does not echo back.
    CHECK(switchblade_mac_clipboard_sync(1) == 1u);
    char *xc_in[] = { (char *)"/bin/sh", (char *)"-c",
                      (char *)"printf invoice | xclip -i -selection clipboard >/dev/null 2>&1", NULL };
    Gui2LinuxChildOpts xopts = { .timeout_ms = 2000 };
    char xsink[16];
    int xcode = 127;
    (void)gui2_linux_run_child(xc_in, &xopts, xsink, sizeof(xsink), &xcode);
    CHECK(xcode == 0);
    sleep_ms(150);
    CHECK(switchblade_mac_clipboard_poll(1, rbuf, sizeof(rbuf)) == 7u && memcmp(rbuf, "invoice", 7) == 0);
    sleep_ms(150);
    CHECK(switchblade_mac_clipboard_poll(1, rbuf, sizeof(rbuf)) == 0u);
    // Copy identical "invoice" again (simulating re-copy after deleting from history).
    (void)gui2_linux_run_child(xc_in, &xopts, xsink, sizeof(xsink), &xcode);
    CHECK(xcode == 0);
    sleep_ms(150);
    CHECK(switchblade_mac_clipboard_poll(1, rbuf, sizeof(rbuf)) == 7u && memcmp(rbuf, "invoice", 7) == 0);
    // Self-write must not be re-recorded when xclip takes ownership.
    CHECK(switchblade_mac_write_clipboard(1, (const uint8_t *)"self-copy", 9u) == 1u);
    sleep_ms(150);
    CHECK(switchblade_mac_clipboard_poll(1, rbuf, sizeof(rbuf)) == 0u);

    xcb_destroy_window(c, win);
    xcb_disconnect(c);
    printf("PASS test_x11_live\n");
}

#include "ctl_framing.h"

typedef struct { const char *s; const uint8_t *r; size_t rl; uint8_t *o; size_t oc; uint64_t ret; } LinCtlJob;
static void *lin_ctl_worker(void *a) {
    LinCtlJob *j = (LinCtlJob *)a;
    j->ret = switchblade_mac_ctl_call((const uint8_t *)j->s, strlen(j->s), j->r, j->rl, j->o, j->oc);
    return NULL;
}
static char *lin_ctl_json(const char *pre, size_t n) {
    size_t pl = strlen(pre);
    char *s = (char *)malloc(n + 1u);
    CHECK(s && n > pl + 2u);
    memcpy(s, pre, pl);
    memset(s + pl, 'x', n - pl - 2u);
    s[n - 2u] = '"'; s[n - 1u] = '}'; s[n] = '\0';
    return s;
}
static uint64_t lin_ctl_take(uint8_t **out, size_t *olen, bool *grew) {
    uint8_t probe[4096];
    *grew = false;
    for (int i = 0; i < 400; i++) {
        uint64_t n = switchblade_mac_ctl_take(1, probe, sizeof(probe));
        if (n == 0u) { sleep_ms(5); continue; }
        uint8_t *b = (uint8_t *)malloc((size_t)(n <= sizeof(probe) ? n + 1u : n));
        CHECK(b != NULL);
        uint64_t got = n;
        if (n <= sizeof(probe)) { memcpy(b, probe, (size_t)n); b[n] = '\0'; }
        else { *grew = true; got = switchblade_mac_ctl_take(1, b, n); CHECK(got > 0u && got < n); }
        *out = b; *olen = (size_t)got;
        return strtoull((const char *)b, NULL, 10);
    }
    return 0u;
}
static void test_ctl_large_and_oversize(const char *root) {
    char sock[256]; snprintf(sock, sizeof(sock), "%s/ctl.sock", root);
    uint8_t eout[256];
    size_t oreq_n = (size_t)SB_CTL_MAX_REQ + 1u, ocap = (size_t)SB_CTL_MAX_RESP + 1u;
    char *oreq = lin_ctl_json("{\"op\":\"x\",\"v\":\"", oreq_n);
    CHECK(switchblade_mac_ctl_call((const uint8_t *)sock, strlen(sock), (const uint8_t *)oreq, oreq_n, eout, sizeof(eout)) == 0u);
    CHECK(switchblade_mac_ctl_start(1, (const uint8_t *)sock, strlen(sock)) == 1u);
    uint8_t *out = (uint8_t *)malloc(ocap); CHECK(out != NULL);
    char *req = lin_ctl_json("{\"op\":\"snippets.add\",\"content\":\"", 70000u);
    char *resp = lin_ctl_json("{\"ok\":true,\"data\":\"", 350000u);
    LinCtlJob j = { sock, (const uint8_t *)req, 70000u, out, ocap, 0u };
    pthread_t th; CHECK(pthread_create(&th, NULL, lin_ctl_worker, &j) == 0);
    uint8_t *tk = NULL; size_t tkn = 0u; bool grew = false;
    uint64_t id = lin_ctl_take(&tk, &tkn, &grew);
    char *tab = tk ? (char *)memchr(tk, '\t', tkn) : NULL;
    CHECK(id > 0u && grew && tab && (tkn - (size_t)(tab + 1 - (char *)tk)) == 70000u && memcmp(tab + 1, req, 70000u) == 0);
    free(tk);
    CHECK(switchblade_mac_ctl_reply(1, id, (const uint8_t *)resp, 350000u) == 1u);
    CHECK(pthread_join(th, NULL) == 0 && j.ret == 350000u && memcmp(out, resp, 350000u) == 0);
    free(req); free(resp);
    const char *ping = "{\"op\":\"status\"}";
    char *oresp = lin_ctl_json("{\"ok\":true,\"data\":\"", (size_t)SB_CTL_MAX_RESP + 1u);
    j = (LinCtlJob){ sock, (const uint8_t *)ping, strlen(ping), out, ocap, 0u };
    CHECK(pthread_create(&th, NULL, lin_ctl_worker, &j) == 0);
    id = lin_ctl_take(&tk, &tkn, &grew); CHECK(id > 0u && !grew); free(tk);
    CHECK(switchblade_mac_ctl_reply(1, id, (const uint8_t *)oresp, (uint64_t)SB_CTL_MAX_RESP + 1u) == 1u);
    CHECK(pthread_join(th, NULL) == 0 && j.ret == sizeof(SB_CTL_ERR_RESP_TOO_LARGE) - 1u);
    CHECK(memcmp(out, SB_CTL_ERR_RESP_TOO_LARGE, j.ret) == 0);
    free(oresp);
    char *mid = lin_ctl_json("{\"ok\":true,\"data\":\"", 1024u);
    j = (LinCtlJob){ sock, (const uint8_t *)ping, strlen(ping), eout, sizeof(eout), 0u };
    CHECK(pthread_create(&th, NULL, lin_ctl_worker, &j) == 0);
    id = lin_ctl_take(&tk, &tkn, &grew); CHECK(id > 0u); free(tk);
    CHECK(switchblade_mac_ctl_reply(1, id, (const uint8_t *)mid, 1024u) == 1u);
    CHECK(pthread_join(th, NULL) == 0 && j.ret == sizeof(SB_CTL_ERR_RESP_TOO_LARGE) - 1u);
    CHECK(memcmp(eout, SB_CTL_ERR_RESP_TOO_LARGE, j.ret) == 0);
    free(mid);
    uint64_t rr = switchblade_mac_ctl_call((const uint8_t *)sock, strlen(sock), (const uint8_t *)oreq, oreq_n, eout, sizeof(eout));
    CHECK(rr == sizeof(SB_CTL_ERR_REQ_TOO_LARGE) - 1u && memcmp(eout, SB_CTL_ERR_REQ_TOO_LARGE, rr) == 0);
    free(oreq); free(out);
    CHECK(switchblade_mac_ctl_stop(1) == 1u);
    printf("PASS test_ctl_large_and_oversize\n");
}
#include "os_linux_test_cases.h"
#include "os_linux_misc_test_cases.h"
#include "os_linux_scope_test_cases.h"

int main(int argc, char **argv) {
    // #143: startup constructor clears ARGV0 before main() while leaving APPIMAGE intact.
    CHECK(getenv("ARGV0") == NULL);
    if (argc > 1 && strcmp(argv[1], "--x11") == 0) {
        test_x11_live();
        return 0;
    }
    char root[] = "/tmp/sb-os-lin-test-XXXXXX";
    CHECK(mkdtemp(root) != NULL);
    test_notify(root);
    test_wayland_secret(root);
    test_clip_image_cap(root);
    test_active_app_wayland(root);
    test_screen_ocr(root);
    test_updater_opt(root);
    test_clip_mime_and_recopy(root);
    test_color_picker(root);
    test_spawn_env_terminal_and_url(root);
    test_wayland_no_data_control_guard(root);
    test_clip_oversize_and_x11_string(root);
    test_tz_offset_refreshes();
    test_ctl_large_and_oversize(root);
    test_terminal_foot_x11_vs_wayland(root);
    test_ctl_no_steal_live_socket(root);
    test_systemd_scope(root);
    (void)sb_upd_rm_rf_nofollow(root, 0);
    printf("ALL PASS\n");
    return 0;
}
