#include "cbor.h"
#include <string.h>
#include <stdio.h>

static size_t head(uint8_t *o, uint8_t major, uint64_t v) {
    major <<= 5;
    if (v < 24) { o[0] = major | v; return 1; }
    if (v <= 0xff) { o[0] = major | 24; o[1] = v; return 2; }
    if (v <= 0xffff) { o[0] = major | 25; o[1] = v >> 8; o[2] = v; return 3; }
    if (v <= 0xffffffffULL) { o[0] = major | 26; for (int i = 0; i < 4; i++) o[1 + i] = v >> (24 - 8 * i); return 5; }
    o[0] = major | 27; for (int i = 0; i < 8; i++) o[1 + i] = v >> (56 - 8 * i); return 9;
}
static size_t text(uint8_t *o, const char *s) { size_t n = strlen(s), h = head(o, 3, n); memcpy(o + h, s, n); return h + n; }

size_t cbor_call(uint8_t *o, size_t cap, const char *app, uint32_t req) {
    if (cap < strlen(app) + 32) return 0;
    size_t k = head(o, 5, 1);
    k += text(o + k, "Call");
    k += head(o + k, 5, 2);
    k += text(o + k, "app"); k += text(o + k, app);
    k += text(o + k, "req"); k += head(o + k, 0, req);
    return k;
}

typedef struct { const uint8_t *b; size_t n, i; } rd_t;
static int rd_head(rd_t *r, uint8_t *major, uint64_t *v) {
    if (r->i >= r->n) return -1;
    uint8_t c = r->b[r->i++], ai = c & 31; *major = c >> 5;
    if (ai < 24) { *v = ai; return 0; }
    int len = ai == 24 ? 1 : ai == 25 ? 2 : ai == 26 ? 4 : ai == 27 ? 8 : -1;
    if (len < 0 || r->i + len > r->n) return -1;
    *v = 0; for (int j = 0; j < len; j++) *v = (*v << 8) | r->b[r->i++];
    return 0;
}
static int rd_text(rd_t *r, char *s, size_t cap) {
    uint8_t m; uint64_t n;
    if (rd_head(r, &m, &n) || m != 3 || r->i + n > r->n) return -1;
    size_t c = n < cap - 1 ? n : cap - 1; memcpy(s, r->b + r->i, c); s[c] = 0; r->i += n; return 0;
}

int cbor_callout(const uint8_t *b, size_t n, uint32_t *checksum, uint64_t *service_us, uint64_t *nn_us, char *err, size_t errcap) {
    rd_t r = { b, n, 0 }; uint8_t m; uint64_t v; char key[32];
    if (rd_head(&r, &m, &v) || m != 5 || v != 1) goto bad;
    if (rd_text(&r, key, sizeof key)) goto bad;
    if (!strcmp(key, "Err")) { if (rd_text(&r, err, errcap)) goto bad; return -1; }
    if (strcmp(key, "CallOut") || rd_head(&r, &m, &v) || m != 5) goto bad;
    for (uint64_t f = v, j = 0; j < f; j++) {
        uint64_t x; if (rd_text(&r, key, sizeof key) || rd_head(&r, &m, &x) || m != 0) goto bad;
        if (!strcmp(key, "checksum")) *checksum = (uint32_t)x;
        else if (!strcmp(key, "service_us")) *service_us = x;
        else if (!strcmp(key, "nn_us")) *nn_us = x;
    }
    return 0;
bad:
    snprintf(err, errcap, "unexpected reply (%u bytes)", (unsigned)n); return -1;
}
