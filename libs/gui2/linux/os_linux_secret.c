// Linux Secret Service (org.freedesktop.secrets) store backing `switchblade_mac_secret_op`.
// Runtime-loads `libsecret-1.so.0` via dlopen so Switchblade adds zero build-time or DT_NEEDED
// dependencies. Fails closed (-1) when no session bus, libsecret, or Secret Service daemon is
// reachable; never writes a plaintext key to disk.
#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "clip_blob_mem.h"
#include "switchblade_abi.h"

#include <dlfcn.h>
#include <pthread.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define SB_SECRET_MAX_NAME 256u
#define SB_SECRET_MAX_VAL  4096u

// ABI-frozen libsecret-1 SecretSchema layout (SECRET_SCHEMA_NONE = 0, STRING = 0).
typedef struct {
    const char *name;
    int         type;
} SbSecretSchemaAttr;

typedef struct {
    const char         *name;
    int                 flags;
    SbSecretSchemaAttr  attributes[32];
    int                 reserved;
    void               *reserved1;
    void               *reserved2;
    void               *reserved3;
    void               *reserved4;
    void               *reserved5;
    void               *reserved6;
    void               *reserved7;
} SbSecretSchema;

typedef struct SbGError SbGError;
typedef char *(*SbSecretLookupFn)(const SbSecretSchema *, void *, SbGError **, ...);
typedef int   (*SbSecretStoreFn)(const SbSecretSchema *, const char *, const char *, const char *, void *, SbGError **, ...);
typedef void  (*SbSecretFreeFn)(char *);
typedef void  (*SbGErrorFreeFn)(SbGError *);

typedef struct {
    bool             tried;
    bool             ready;
    SbSecretLookupFn lookup;
    SbSecretStoreFn  store;
    SbSecretFreeFn   pw_free;
    SbGErrorFreeFn   err_free;
} SbLibSecret;

static pthread_mutex_t g_sec_mu = PTHREAD_MUTEX_INITIALIZER;
static SbLibSecret     g_sec;

static const SbSecretSchema kSbSchema = {
    .name = "anomaly.switchblade.secret.v1",
    .flags = 0,
    .attributes = {
        { "service", 0 },
        { "account", 0 },
        { NULL, 0 },
    },
};

// Handles are intentionally never dlclose'd because GLib/GObject registers process-global types.
static bool sb_libsecret_load(void) {
    pthread_mutex_lock(&g_sec_mu);
    if (!g_sec.tried) {
        g_sec.tried = true;
        void *dl = dlopen("libsecret-1.so.0", RTLD_LAZY | RTLD_LOCAL);
        void *gl = dlopen("libglib-2.0.so.0", RTLD_LAZY | RTLD_LOCAL);
        if (dl && gl) {
            g_sec.lookup = (SbSecretLookupFn)dlsym(dl, "secret_password_lookup_sync");
            g_sec.store = (SbSecretStoreFn)dlsym(dl, "secret_password_store_sync");
            g_sec.pw_free = (SbSecretFreeFn)dlsym(dl, "secret_password_free");
            g_sec.err_free = (SbGErrorFreeFn)dlsym(gl, "g_error_free");
            g_sec.ready = (g_sec.lookup && g_sec.store && g_sec.pw_free && g_sec.err_free);
        }
    }
    bool ok = g_sec.ready;
    pthread_mutex_unlock(&g_sec_mu);
    return ok;
}

static bool sb_copy_name(char *dst, size_t cap, const uint8_t *src, uint64_t len) {
    if (!src || len == 0u || len >= cap) return false;
    if (memchr(src, '\0', (size_t)len) != NULL) return false;
    memcpy(dst, src, (size_t)len);
    dst[len] = '\0';
    return true;
}

static int sb_hex_nibble(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return 10 + (c - 'a');
    if (c >= 'A' && c <= 'F') return 10 + (c - 'A');
    return -1;
}

int64_t switchblade_mac_secret_op(
    uint64_t op,
    const uint8_t *service, uint64_t service_len,
    const uint8_t *account, uint64_t account_len,
    const uint8_t *val, uint64_t val_len,
    uint8_t *out, uint64_t out_cap
) {
    char svc[SB_SECRET_MAX_NAME + 1u];
    char acct[SB_SECRET_MAX_NAME + 1u];
    if (!sb_copy_name(svc, sizeof(svc), service, service_len) ||
        !sb_copy_name(acct, sizeof(acct), account, account_len)) {
        return -1;
    }
    const char *bus = getenv("DBUS_SESSION_BUS_ADDRESS");
    if (!bus || !bus[0]) return -1;
    if (!sb_libsecret_load()) return -1;

    if (op == SWITCHBLADE_SECRET_OP_GET) {
        SbGError *err = NULL;
        char *pw = g_sec.lookup(&kSbSchema, NULL, &err, "service", svc, "account", acct, NULL);
        if (err) {
            g_sec.err_free(err);
            if (pw) g_sec.pw_free(pw);
            return -1;
        }
        if (!pw) return 0;
        size_t hlen = strlen(pw);
        if (hlen == 0u) {
            g_sec.pw_free(pw);
            return 0;
        }
        if ((hlen & 1u) != 0u || hlen / 2u > SB_SECRET_MAX_VAL) {
            g_sec.pw_free(pw);
            return -1;
        }
        size_t blen = hlen / 2u;
        if (!out || (uint64_t)blen > out_cap) {
            g_sec.pw_free(pw);
            return -2;
        }
        for (size_t i = 0u; i < blen; i++) {
            int hi = sb_hex_nibble(pw[i * 2u]);
            int lo = sb_hex_nibble(pw[i * 2u + 1u]);
            if (hi < 0 || lo < 0) {
                sb_clip_blob_wipe(out, blen);
                g_sec.pw_free(pw);
                return -1;
            }
            out[i] = (uint8_t)((hi << 4) | lo);
        }
        g_sec.pw_free(pw);
        return (int64_t)blen;
    }

    if (op == SWITCHBLADE_SECRET_OP_SET) {
        static const char kHex[] = "0123456789abcdef";
        if (!val || val_len == 0u || val_len > SB_SECRET_MAX_VAL) return -1;
        size_t hlen = (size_t)val_len * 2u;
        char *hex = (char *)malloc(hlen + 1u);
        if (!hex) return -1;
        for (size_t i = 0u; i < (size_t)val_len; i++) {
            hex[i * 2u] = kHex[(val[i] >> 4) & 0x0Fu];
            hex[i * 2u + 1u] = kHex[val[i] & 0x0Fu];
        }
        hex[hlen] = '\0';
        SbGError *err = NULL;
        int ok = g_sec.store(&kSbSchema, "default", "Compass Clipboard Encryption Key",
                             hex, NULL, &err, "service", svc, "account", acct, NULL);
        sb_clip_blob_wipe(hex, hlen);
        free(hex);
        if (err) {
            g_sec.err_free(err);
            return -1;
        }
        return ok ? 1 : -1;
    }

    return -1;
}