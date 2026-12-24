#include "r2q.h"
#include <stdlib.h>
#include <string.h>

static uint32_t rd(const uint8_t *b, size_t *o) { uint32_t v = b[*o] | b[*o + 1] << 8 | b[*o + 2] << 16 | (uint32_t)b[*o + 3] << 24; *o += 4; return v; }

int r2q_parse(r2q_model *m, const uint8_t *b, size_t n) {
    if (n < 8 || memcmp(b, "R2Q1", 4)) return -1;
    size_t o = 4; uint32_t L = rd(b, &o);
    if (L == 0 || L > R2Q_MAX_LAYERS) return -2;
    m->n = L;
    for (uint32_t k = 0; k < L; k++) {
        r2q_layer *l = &m->l[k];
        if (o + 20 > n) return -3;
        l->inn = rd(b, &o); l->out = rd(b, &o); l->zin = (int32_t)rd(b, &o); l->zout = (int32_t)rd(b, &o); l->relu = rd(b, &o) != 0;
        if (l->inn > R2Q_MAX_WIDTH || l->out > R2Q_MAX_WIDTH || o + 12 * l->out + (size_t)l->out * l->inn > n) return -4;
        // the 32-bit parameters are copied to RAM (the blob may be unaligned, and in flash on the ESP32); little-endian host
        int32_t *q = malloc(12 * l->out);
        if (!q) return -5;
        memcpy(q, b + o, 12 * l->out); o += 12 * l->out;
        l->mult = q; l->shift = q + l->out; l->bias = q + 2 * l->out;
        l->w = (const int8_t *)(b + o); o += (size_t)l->out * l->inn;
        l->wsum = malloc(4 * l->out);
        if (!l->wsum) return -5;
        for (uint32_t r = 0; r < l->out; r++) {
            uint32_t s = 0; const int8_t *w = l->w + (size_t)r * l->inn;
            for (uint32_t i = 0; i < l->inn; i++) s += (uint32_t)(int32_t)w[i];
            l->wsum[r] = (int32_t)s;
        }
    }
    return o == n ? 0 : -7;
}

// SaturatingRoundingDoublingHighMul, RoundingDivideByPOT, MultiplyByQuantizedMultiplier (as in r2q.rs)
static inline int32_t srdhm(int32_t a, int32_t b) {
    if (a == INT32_MIN && b == INT32_MIN) return INT32_MAX;
    int64_t ab = (int64_t)a * b, nudge = ab >= 0 ? (1LL << 30) : 1 - (1LL << 30);
    return (int32_t)((ab + nudge) / (1LL << 31));
}
static inline int32_t rdivpot(int32_t x, int32_t e) {
    if (e == 0) return x;
    int32_t mask = (int32_t)((1u << e) - 1), rem = x & mask, thr = (mask >> 1) + (x < 0);
    return (x >> e) + (rem > thr);
}
static inline int32_t mbqm(int32_t x, int32_t m, int32_t sh) {
    int32_t left = sh > 0 ? sh : 0, right = sh < 0 ? -sh : 0;
    return rdivpot(srdhm((int32_t)((uint32_t)x << left), m), right);
}

static void fc(const r2q_layer *l, const int8_t *x, int8_t *y) {
    int32_t lo = l->relu ? l->zout : -128;
    for (uint32_t o = 0; o < l->out; o++) {
        const int8_t *w = l->w + (size_t)o * l->inn;
        // acc = bias + sum w*(x - zin) = bias + sum w*x - zin*sum w, in wrapping 32-bit arithmetic (as Rust release)
        uint32_t acc = 0; uint32_t i = 0;
        for (; i + 4 <= l->inn; i += 4)
            acc += (uint32_t)(w[i] * x[i] + w[i + 1] * x[i + 1] + w[i + 2] * x[i + 2] + w[i + 3] * x[i + 3]);
        for (; i < l->inn; i++) acc += (uint32_t)(w[i] * x[i]);
        acc += (uint32_t)l->bias[o] - (uint32_t)l->zin * (uint32_t)l->wsum[o];
        int32_t v = mbqm((int32_t)acc, l->mult[o], l->shift[o]) + l->zout;
        y[o] = (int8_t)(v < lo ? lo : v > 127 ? 127 : v);
    }
}

int r2q_to_ram(r2q_model *m) {
    int8_t *c[R2Q_MAX_LAYERS] = { 0 };
    for (int k = 0; k < m->n; k++) {
        size_t sz = (size_t)m->l[k].out * m->l[k].inn;
        if (!(c[k] = malloc(sz))) { for (int j = 0; j < k; j++) free(c[j]); return -1; }
        memcpy(c[k], m->l[k].w, sz);
    }
    for (int k = 0; k < m->n; k++) m->l[k].w = c[k];
    return 0;
}

int r2q_infer(const r2q_model *m, const int8_t *x, int8_t *y) {
    static int8_t a[R2Q_MAX_WIDTH], b[R2Q_MAX_WIDTH];
    const int8_t *in = x;
    for (int k = 0; k < m->n; k++) {
        int8_t *out = (k == m->n - 1) ? y : (k & 1 ? b : a);
        fc(&m->l[k], in, out); in = out;
    }
    return 0;
}
