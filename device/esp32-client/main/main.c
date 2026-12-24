// RETROSPECT device-tier client (E8, PREREG D6): an ESP32 that invokes a function deployed on an edge agent.
// Same wire protocol and trust model as the agents: TLS 1.3 with Ed25519 identities on both sides, the agent's
// certificate pinned by SHA-256, length-prefixed CBOR frames, and the device's pin distributed by the controller in
// the signed peer list (a device may only send Req::Call).
//
// Configuration arrives on UART0 at boot, one line, and is kept in RAM only (no credentials in flash):
//   CFG ssid=<s>;pass=<p>;host=<ip>;port=<n>;pin=<64 hex>;app=<app>;n=<calls>;rate=<Hz>;ps=<0|1>;tag=<t>
// Output: one JSON line per call on UART0, between "R2DEV BEGIN" and "R2DEV DONE".
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "freertos/FreeRTOS.h"
#include "freertos/event_groups.h"
#include "freertos/task.h"
#include "driver/uart.h"
#include "esp_event.h"
#include "esp_mac.h"
#include "esp_netif.h"
#include "esp_timer.h"
#include "esp_wifi.h"
#include "nvs_flash.h"
#include "lwip/sockets.h"
#include <wolfssl/wolfcrypt/settings.h>
#include <wolfssl/ssl.h>
#include <wolfssl/wolfcrypt/sha256.h>
#include <wolfssl/wolfcrypt/hash.h>
#include "cbor.h"
#include "r2q.h"

extern const uint8_t key_start[] asm("_binary_key_pk8_start");
extern const uint8_t key_end[] asm("_binary_key_pk8_end");
extern const uint8_t cert_start[] asm("_binary_cert_der_start");
extern const uint8_t cert_end[] asm("_binary_cert_der_end");

typedef struct {
    char ssid[33], pass[65], host[40], app[48], tag[32], mode[12], model[12], slo[64];
    uint8_t pin[32];
    int port, n, ps;
    double rate;
} cfg_t;
static cfg_t C;

static EventGroupHandle_t wifi_ev;
#define WIFI_UP BIT0

static int hexval(char c) { return c >= '0' && c <= '9' ? c - '0' : c >= 'a' && c <= 'f' ? c - 'a' + 10 : c >= 'A' && c <= 'F' ? c - 'A' + 10 : -1; }

static void kv(char *k, char *v) {
    if (!strcmp(k, "ssid")) strlcpy(C.ssid, v, sizeof C.ssid);
    else if (!strcmp(k, "pass")) strlcpy(C.pass, v, sizeof C.pass);
    else if (!strcmp(k, "host")) strlcpy(C.host, v, sizeof C.host);
    else if (!strcmp(k, "app")) strlcpy(C.app, v, sizeof C.app);
    else if (!strcmp(k, "tag")) strlcpy(C.tag, v, sizeof C.tag);
    else if (!strcmp(k, "mode")) strlcpy(C.mode, v, sizeof C.mode);
    else if (!strcmp(k, "model")) strlcpy(C.model, v, sizeof C.model);
    else if (!strcmp(k, "slo")) strlcpy(C.slo, v, sizeof C.slo);
    else if (!strcmp(k, "port")) C.port = atoi(v);
    else if (!strcmp(k, "n")) C.n = atoi(v);
    else if (!strcmp(k, "ps")) C.ps = atoi(v);
    else if (!strcmp(k, "rate")) C.rate = atof(v);
    else if (!strcmp(k, "pin") && strlen(v) == 64)
        for (int i = 0; i < 32; i++) C.pin[i] = (hexval(v[2 * i]) << 4) | hexval(v[2 * i + 1]);
}

// Wait for the CFG line, announcing readiness every second.
static void read_cfg(void) {
    uart_driver_install(UART_NUM_0, 1024, 0, 0, NULL, 0);
    char line[512]; int k = 0; int64_t last = 0;
    uint8_t mac[6]; esp_read_mac(mac, ESP_MAC_WIFI_STA);
    for (;;) {
        if (esp_timer_get_time() - last > 1000000) {
            printf("R2DEV READY mac=%02x:%02x:%02x:%02x:%02x:%02x\n", mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]);
            last = esp_timer_get_time();
        }
        uint8_t c;
        if (uart_read_bytes(UART_NUM_0, &c, 1, pdMS_TO_TICKS(50)) != 1) continue;
        if (c == '\r') continue;
        if (c != '\n') { if (k < (int)sizeof line - 1) line[k++] = c; continue; }
        line[k] = 0; k = 0;
        if (strncmp(line, "CFG ", 4)) continue;
        memset(&C, 0, sizeof C); C.port = 7000; C.n = 100; C.rate = 10; strcpy(C.mode, "call");
        for (char *save = NULL, *t = strtok_r(line + 4, ";", &save); t; t = strtok_r(NULL, ";", &save)) {
            char *eq = strchr(t, '='); if (!eq) continue; *eq = 0; kv(t, eq + 1);
        }
        memset(line, 0, sizeof line);
        printf("R2DEV CFG ok mode=%s host=%s port=%d app=%s n=%d rate=%.1f ps=%d tag=%s\n", C.mode, C.host, C.port, C.app, C.n, C.rate, C.ps, C.tag);
        return;
    }
}

static void on_wifi(void *arg, esp_event_base_t base, int32_t id, void *data) {
    if (base == WIFI_EVENT && id == WIFI_EVENT_STA_START) esp_wifi_connect();
    else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED) { xEventGroupClearBits(wifi_ev, WIFI_UP); esp_wifi_connect(); }
    else if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) xEventGroupSetBits(wifi_ev, WIFI_UP);
}

static int64_t wifi_up(void) {
    int64_t t0 = esp_timer_get_time();
    wifi_ev = xEventGroupCreate();
    esp_netif_init(); esp_event_loop_create_default(); esp_netif_create_default_wifi_sta();
    wifi_init_config_t ic = WIFI_INIT_CONFIG_DEFAULT(); esp_wifi_init(&ic);
    esp_event_handler_instance_register(WIFI_EVENT, ESP_EVENT_ANY_ID, on_wifi, NULL, NULL);
    esp_event_handler_instance_register(IP_EVENT, IP_EVENT_STA_GOT_IP, on_wifi, NULL, NULL);
    wifi_config_t wc = { 0 };
    strlcpy((char *)wc.sta.ssid, C.ssid, sizeof wc.sta.ssid); strlcpy((char *)wc.sta.password, C.pass, sizeof wc.sta.password);
    memset(C.pass, 0, sizeof C.pass);
    esp_wifi_set_mode(WIFI_MODE_STA); esp_wifi_set_config(WIFI_IF_STA, &wc); memset(&wc, 0, sizeof wc);
    esp_wifi_set_storage(WIFI_STORAGE_RAM);
    esp_wifi_start();
    esp_wifi_set_ps(C.ps ? WIFI_PS_MIN_MODEM : WIFI_PS_NONE);
    xEventGroupWaitBits(wifi_ev, WIFI_UP, pdFALSE, pdTRUE, portMAX_DELAY);
    return esp_timer_get_time() - t0;
}

static void my_ip(char *s, size_t n) {
    esp_netif_ip_info_t ip = { 0 };
    esp_netif_get_ip_info(esp_netif_get_handle_from_ifkey("WIFI_STA_DEF"), &ip);
    snprintf(s, n, IPSTR, IP2STR(&ip.ip));
}

static int rssi(void) { wifi_ap_record_t ap; return esp_wifi_sta_get_ap_info(&ap) == ESP_OK ? ap.rssi : 0; }

static int read_all(WOLFSSL *ssl, uint8_t *b, int n) {
    for (int k = 0; k < n;) { int r = wolfSSL_read(ssl, b + k, n - k); if (r <= 0) return -1; k += r; }
    return n;
}

// ---- local INT8 kernel (E8 point 4): the four MLPs of the FPGA audit and its 1000 vectors each, embedded in flash
#define EMB(n) extern const uint8_t n##_start[] asm("_binary_" #n "_start"); extern const uint8_t n##_end[] asm("_binary_" #n "_end");
EMB(mlp64_r2q) EMB(mlp64_in_bin) EMB(mlp64_exp_bin) EMB(mlp128_r2q) EMB(mlp128_in_bin) EMB(mlp128_exp_bin)
EMB(mlp256_r2q) EMB(mlp256_in_bin) EMB(mlp256_exp_bin) EMB(mlp512_r2q) EMB(mlp512_in_bin) EMB(mlp512_exp_bin)
typedef struct { const char *name; const uint8_t *m, *me, *x, *xe, *y; } emb_t;
static const emb_t MODELS[] = {
    { "mlp64", mlp64_r2q_start, mlp64_r2q_end, mlp64_in_bin_start, mlp64_in_bin_end, mlp64_exp_bin_start },
    { "mlp128", mlp128_r2q_start, mlp128_r2q_end, mlp128_in_bin_start, mlp128_in_bin_end, mlp128_exp_bin_start },
    { "mlp256", mlp256_r2q_start, mlp256_r2q_end, mlp256_in_bin_start, mlp256_in_bin_end, mlp256_exp_bin_start },
    { "mlp512", mlp512_r2q_start, mlp512_r2q_end, mlp512_in_bin_start, mlp512_in_bin_end, mlp512_exp_bin_start },
};
static int cmp_u32(const void *a, const void *b) { uint32_t x = *(const uint32_t *)a, y = *(const uint32_t *)b; return x < y ? -1 : x > y; }

static r2q_model *model_by_name(const char *name) {
    static r2q_model M[4]; static int ok[4];
    for (int k = 0; k < 4; k++)
        if (!strcmp(MODELS[k].name, name)) {
            if (!ok[k]) ok[k] = r2q_parse(&M[k], MODELS[k].m, MODELS[k].me - MODELS[k].m) == 0;
            return ok[k] ? &M[k] : NULL;
        }
    return NULL;
}

// Audit: every vector of every model, outputs compared byte for byte with the reference, time per inference.
static void run_audit(void) {
    static uint32_t dt[1000]; int8_t y[R2Q_MAX_WIDTH];
    printf("R2DEV BEGIN {\"tag\":\"%s\",\"mode\":\"audit\",\"cpu_mhz\":%d,\"heap_free\":%u}\n", C.tag, CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ, (unsigned)esp_get_free_heap_size());
    for (int pass = 0; pass < 2; pass++)
    for (int k = 0; k < 4; k++) {
        const emb_t *e = &MODELS[k]; r2q_model *m = model_by_name(e->name);
        if (!m) { printf("R2DEV ERROR parse %s\n", e->name); continue; }
        // pass 0: weights read from flash (through the 32 KB cache); pass 1: weights copied to RAM, when they fit
        if (pass == 1 && r2q_to_ram(m)) continue;
        uint32_t I = r2q_in(m), O = r2q_out(m), N = (e->xe - e->x) / I, mis = 0; uint64_t sum = 0;
        if (N > 1000) N = 1000;
        for (uint32_t i = 0; i < N; i++) {
            int64_t t = esp_timer_get_time();
            r2q_infer(m, (const int8_t *)e->x + (size_t)i * I, y);
            dt[i] = esp_timer_get_time() - t; sum += dt[i];
            mis += memcmp(y, e->y + (size_t)i * O, O) != 0;
        }
        qsort(dt, N, sizeof dt[0], cmp_u32);
        printf("{\"model\":\"%s\",\"weights\":\"%s\",\"n\":%lu,\"mismatch\":%lu,\"p50_us\":%lu,\"p99_us\":%lu,\"mean_us\":%.1f}\n", e->name, pass ? "ram" : "flash", (unsigned long)N,
               (unsigned long)mis, (unsigned long)dt[N / 2], (unsigned long)dt[(N * 99) / 100], (double)sum / N);
    }
    printf("R2DEV DONE\n");
}

// ---- one remote call on an open session (E8): returns the end-to-end time, or -1
static int64_t remote_call(WOLFSSL *ssl, uint32_t req, uint32_t *ck, uint64_t *svc, uint64_t *nn) {
    uint8_t buf[256], hdr[4]; char err[96];
    size_t m = cbor_call(buf + 4, sizeof buf - 4, C.app, req);
    buf[0] = m; buf[1] = m >> 8; buf[2] = m >> 16; buf[3] = m >> 24;
    int64_t ts = esp_timer_get_time();
    if (wolfSSL_write(ssl, buf, m + 4) != (int)(m + 4) || read_all(ssl, hdr, 4) < 0) return -1;
    uint32_t len = hdr[0] | hdr[1] << 8 | hdr[2] << 16 | (uint32_t)hdr[3] << 24;
    if (len > sizeof buf || read_all(ssl, buf, len) < 0) return -1;
    int64_t e2e = esp_timer_get_time() - ts;
    if (cbor_callout(buf, len, ck, svc, nn, err, sizeof err)) { printf("R2DEV WARN call %lu: %s\n", (unsigned long)req, err); return -1; }
    return e2e;
}

// ---- the guest's request input and output checksum (guests/src/lib.rs), so that local and remote results compare
static void guest_input(uint32_t req, int8_t *x, int n) {
    uint32_t s = req * 2654435761u + 12345u;
    for (int i = 0; i < n; i++) { s = s * 1664525u + 1013904223u; x[i] = (int8_t)(s >> 24); }
}
static uint32_t guest_checksum(const int8_t *y, int n) {
    uint32_t h = 2166136261u;
    for (int i = 0; i < n; i++) h = (h ^ (uint8_t)y[i]) * 16777619u;
    return h | 1;
}

// ---- sliding p99 estimate over the last W samples of one binding
#define W 50
typedef struct { uint32_t v[W]; int n, k; } win_t;
static void win_add(win_t *w, uint32_t x) { w->v[w->k] = x; w->k = (w->k + 1) % W; if (w->n < W) w->n++; }
static uint32_t win_p99(const win_t *w) {
    uint32_t t[W]; memcpy(t, w->v, w->n * sizeof t[0]); qsort(t, w->n, sizeof t[0], cmp_u32);
    return w->n ? t[(w->n * 99) / 100 < w->n ? (w->n * 99) / 100 : w->n - 1] : UINT32_MAX;
}

// Rebinding on the device (E8 point 4), with the controller's rule (Fig. seq-rebind): the binding is kept until two
// consecutive calls miss the objective; then the other binding is probed with K fresh calls and chosen if it meets the
// objective or is faster than the current one; every decision is followed by a hold of H calls. A remote binding returns
// to the local kernel (preferred) after two good periodic probes. slo=<ms>/<ms>/... are equal-length phases of the n
// calls. Every 20 calls the other binding also runs the same request, which compares local and remote outputs.
// (A first version re-decided every call on sliding windows and probed only every 20 calls: one outlier then pinned
// the sparse remote estimate for hundreds of calls; PREREG D10.)
static void run_rebind(WOLFSSL *ssl) {
    r2q_model *m = model_by_name(C.model);
    if (!m) { printf("R2DEV ERROR model %s\n", C.model); return; }
    int in_ram = r2q_to_ram(m) == 0;
    double slo[8]; int ns = 0;
    for (char *save = NULL, *t = strtok_r(C.slo, "/", &save); t && ns < 8; t = strtok_r(NULL, "/", &save)) slo[ns++] = atof(t);
    if (!ns) slo[ns++] = 10;
    win_t wl = { 0 }, wr = { 0 }; int8_t x[64], y[R2Q_MAX_WIDTH]; uint32_t ck; uint64_t svc, nn;
    // initial estimates: 50 local runs and 50 remote calls
    for (int i = 0; i < W; i++) {
        guest_input(1000000 + i, x, 64); int64_t t = esp_timer_get_time(); r2q_infer(m, x, y); win_add(&wl, esp_timer_get_time() - t);
        int64_t e = remote_call(ssl, 1000000 + i, &ck, &svc, &nn); if (e >= 0) win_add(&wr, e);
    }
    printf("{\"init\":1,\"local_p99_us\":%lu,\"remote_p99_us\":%lu,\"weights\":\"%s\"}\n", (unsigned long)win_p99(&wl), (unsigned long)win_p99(&wr), in_ram ? "ram" : "flash");
    int64_t period = (int64_t)(1e6 / C.rate), next = esp_timer_get_time();
    enum { K = 5, H = 20 };
    int remote = 0, viol = 0, hold = 0, good = 0;
    for (int i = 0; i < C.n; i++) {
        double s = slo[(i * ns) / C.n]; uint32_t slo_us = s * 1000;
        int burst = 0, switched = 0;
        if (hold > 0) hold--;
        else if (viol >= 2) {
            // probe the other binding with K fresh calls; its estimate is replaced by them
            win_t f = { 0 };
            for (int k = 0; k < K; k++) {
                guest_input(2000000 + i * K + k, x, 64); int64_t e;
                if (!remote) e = remote_call(ssl, 2000000 + i * K + k, &ck, &svc, &nn);
                else { int64_t t = esp_timer_get_time(); r2q_infer(m, x, y); e = esp_timer_get_time() - t; }
                if (e >= 0) win_add(&f, e);
            }
            burst = K;
            uint32_t fp = win_p99(&f), cp = win_p99(remote ? &wr : &wl);
            if (remote) wl = f; else wr = f;
            if (fp <= slo_us || fp < cp) { remote = !remote; switched = 1; }
            viol = 0; hold = H; good = 0;
        } else if (remote && good >= 2) { remote = 0; switched = 1; viol = 0; hold = H; good = 0; }
        uint32_t lp = win_p99(&wl), rp = win_p99(&wr);
        int probe = (i % 20) == 19;
        int64_t lat = -1, other = -1; uint32_t ckl = 0, ckr = 0;
        guest_input(i, x, 64);
        for (int pass = 0; pass < (probe ? 2 : 1); pass++) {
            int use_remote = pass ? !remote : remote;
            int64_t e;
            if (use_remote) { e = remote_call(ssl, i, &ckr, &svc, &nn); if (e >= 0) win_add(&wr, e); }
            else { int64_t t = esp_timer_get_time(); r2q_infer(m, x, y); e = esp_timer_get_time() - t; win_add(&wl, e); ckl = guest_checksum(y, r2q_out(m)); }
            if (pass) { other = e; if (remote) good = (e >= 0 && e <= slo_us) ? good + 1 : 0; } else lat = e;
        }
        int met = lat >= 0 && lat <= slo_us;
        viol = met ? 0 : viol + 1;
        printf("{\"i\":%d,\"slo_ms\":%.1f,\"binding\":\"%s\",\"lat_us\":%lld,\"met\":%d,\"local_p99_us\":%lu,\"remote_p99_us\":%lu,\"probe\":%d,\"other_us\":%lld,\"agree\":%d,\"burst\":%d,\"switched\":%d,\"rssi\":%d}\n",
               i, s, remote ? "remote" : "local", lat, met, (unsigned long)lp, (unsigned long)rp, probe, other,
               probe ? (ckl == ckr) : -1, burst, switched, (i % 50) ? 0 : rssi());
        next += period;
        int64_t wait = next - esp_timer_get_time();
        if (wait > 0) vTaskDelay(pdMS_TO_TICKS(wait / 1000)); else next = esp_timer_get_time();
    }
}

void app_main(void) {
    nvs_flash_init();
    read_cfg();
    if (!strcmp(C.mode, "audit")) { run_audit(); return; }
    int64_t join_us = wifi_up();
    wolfSSL_Init();
    WOLFSSL_CTX *ctx = wolfSSL_CTX_new(wolfTLSv1_3_client_method());
    int rc_cert = ctx ? wolfSSL_CTX_use_certificate_buffer(ctx, cert_start, cert_end - cert_start, WOLFSSL_FILETYPE_ASN1) : -1;
    int rc_key = ctx ? wolfSSL_CTX_use_PrivateKey_buffer(ctx, key_start, key_end - key_start, WOLFSSL_FILETYPE_ASN1) : -1;
    if (rc_cert != WOLFSSL_SUCCESS || rc_key != WOLFSSL_SUCCESS) {
        printf("R2DEV ERROR identity cert=%d key=%d\n", rc_cert, rc_key); return;
    }
    // Trust is by pinning, checked right after the handshake and before any request (as in r2_core::tls)
    wolfSSL_CTX_set_verify(ctx, WOLFSSL_VERIFY_NONE, NULL);

    struct sockaddr_in sa = { .sin_family = AF_INET, .sin_port = htons(C.port) };
    inet_pton(AF_INET, C.host, &sa.sin_addr);
    int64_t t0 = esp_timer_get_time();
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    int one = 1; setsockopt(fd, IPPROTO_TCP, TCP_NODELAY, &one, sizeof one);
    if (connect(fd, (struct sockaddr *)&sa, sizeof sa)) { printf("R2DEV ERROR connect\n"); return; }
    int64_t tcp_us = esp_timer_get_time() - t0;
    WOLFSSL *ssl = wolfSSL_new(ctx); wolfSSL_set_fd(ssl, fd);
    t0 = esp_timer_get_time();
    if (wolfSSL_connect(ssl) != WOLFSSL_SUCCESS) { printf("R2DEV ERROR handshake %d\n", wolfSSL_get_error(ssl, 0)); return; }
    int64_t hs_us = esp_timer_get_time() - t0;
    WOLFSSL_X509 *x = wolfSSL_get_peer_certificate(ssl); int dl = 0;
    const unsigned char *der = x ? wolfSSL_X509_get_der(x, &dl) : NULL;
    uint8_t h[32];
    if (!der || wc_Sha256Hash(der, dl, h) || memcmp(h, C.pin, 32)) { printf("R2DEV ERROR pin mismatch\n"); return; }
    // the peer certificate stays owned by the session (KEEP_PEER_CERT)
    char ip[20]; my_ip(ip, sizeof ip);
    printf("R2DEV BEGIN {\"tag\":\"%s\",\"ip\":\"%s\",\"mode\":\"%s\",\"join_us\":%lld,\"tcp_us\":%lld,\"handshake_us\":%lld,\"cipher\":\"%s\",\"rssi\":%d,\"heap_free\":%u}\n",
           C.tag, ip, C.mode, join_us, tcp_us, hs_us, wolfSSL_get_cipher(ssl), rssi(), (unsigned)esp_get_free_heap_size());
    if (!strcmp(C.mode, "rebind")) { run_rebind(ssl); wolfSSL_shutdown(ssl); wolfSSL_free(ssl); close(fd); printf("R2DEV DONE\n"); return; }

    uint8_t buf[256], hdr[4]; char err[96];
    int64_t period = (int64_t)(1e6 / C.rate), next = esp_timer_get_time();
    for (int i = 0; i < C.n; i++) {
        size_t m = cbor_call(buf + 4, sizeof buf - 4, C.app, i);
        buf[0] = m; buf[1] = m >> 8; buf[2] = m >> 16; buf[3] = m >> 24;
        int64_t ts = esp_timer_get_time();
        if (wolfSSL_write(ssl, buf, m + 4) != (int)(m + 4) || read_all(ssl, hdr, 4) < 0) { printf("R2DEV ERROR io at %d\n", i); break; }
        uint32_t len = hdr[0] | hdr[1] << 8 | hdr[2] << 16 | (uint32_t)hdr[3] << 24;
        if (len > sizeof buf || read_all(ssl, buf, len) < 0) { printf("R2DEV ERROR frame at %d\n", i); break; }
        int64_t e2e = esp_timer_get_time() - ts;
        uint32_t ck = 0; uint64_t svc = 0, nn = 0;
        if (cbor_callout(buf, len, &ck, &svc, &nn, err, sizeof err)) { printf("R2DEV ERROR call %d: %s\n", i, err); break; }
        printf("{\"i\":%d,\"e2e_us\":%lld,\"service_us\":%llu,\"nn_us\":%llu,\"checksum\":%lu,\"rssi\":%d}\n", i, e2e, svc, nn, (unsigned long)ck, (i % 50) ? 0 : rssi());
        next += period;
        int64_t wait = next - esp_timer_get_time();
        if (wait > 0) vTaskDelay(pdMS_TO_TICKS(wait / 1000)); else next = esp_timer_get_time();
    }
    wolfSSL_shutdown(ssl); wolfSSL_free(ssl); close(fd);
    printf("R2DEV DONE\n");
}
