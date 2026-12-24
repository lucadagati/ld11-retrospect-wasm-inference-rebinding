// RETROSPECT r2q kernel in C (E8): R2Q1 fully connected INT8 models, bit-exact with crates/r2-core/src/r2q.rs
// (TFLite FULLY_CONNECTED, per-channel Q31 requantisation). Weights stay where the model blob is (flash on the ESP32).
#pragma once
#include <stddef.h>
#include <stdint.h>
#define R2Q_MAX_LAYERS 8
#define R2Q_MAX_WIDTH 1024
typedef struct { uint32_t inn, out; int32_t zin, zout; int relu; const int32_t *mult, *shift, *bias; const int8_t *w; int32_t *wsum; } r2q_layer;
typedef struct { int n; r2q_layer l[R2Q_MAX_LAYERS]; } r2q_model;
int r2q_parse(r2q_model *m, const uint8_t *b, size_t n);   // 0 on success; allocates the per-row weight sums
int r2q_to_ram(r2q_model *m);  // copies the weights to RAM if they fit (0 on success, model unchanged otherwise)
int r2q_infer(const r2q_model *m, const int8_t *x, int8_t *y);  // y gets m->l[n-1].out values
static inline uint32_t r2q_in(const r2q_model *m) { return m->l[0].inn; }
static inline uint32_t r2q_out(const r2q_model *m) { return m->l[m->n - 1].out; }
