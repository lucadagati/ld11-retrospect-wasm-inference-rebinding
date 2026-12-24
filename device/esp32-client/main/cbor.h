// Minimal CBOR for the RETROSPECT wire format (ciborium, serde externally tagged enums): exactly what E8 needs.
#pragma once
#include <stddef.h>
#include <stdint.h>
size_t cbor_call(uint8_t *out, size_t cap, const char *app, uint32_t req);   // {"Call": {"app": app, "req": req}}
// Parses {"CallOut": {"checksum": u, "service_us": u, "nn_us": u}} (returns 0) or {"Err": "..."} (returns -1, err filled)
int cbor_callout(const uint8_t *b, size_t n, uint32_t *checksum, uint64_t *service_us, uint64_t *nn_us, char *err, size_t errcap);
