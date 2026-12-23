// Motore MLP INT8 per LD11 (RETROSPECT, motore "fpga" dietro WASI-NN) su USB104 A7.
// Semantica bit-exact con r2/crates/r2-core/src/r2q.rs (TFLite fixed point):
//   acc = bias + sum (x - zin) * w        (int32, wrap)
//   v   = RoundingDivideByPOT(SRDHM(acc << max(sh,0), mult), max(-sh,0)) + zout ; clamp [relu ? zout : -128, 127]
// 16 corsie MAC (un canale d'uscita per corsia e per passata), pesi in BRAM (WD byte per corsia),
// bias/mult/shift per canale (CH canali), buffer delle attivazioni A/B da ACT byte.
// Gli accumulatori vengono copiati in registri ombra: la riquantizzazione di una passata (sequenziale, ~13 cicli
// per canale, moltiplicazione 32x32 a 8 bit per ciclo, senza DSP) si sovrappone ai MAC della passata successiva.
//
// Protocollo UART 8N1, campi little-endian.
//   'P'                      -> 'K' 2 16 WD16 ACT16 CH16                 (9 byte: versione, corsie, capacita')
//   'W' a24 n24 dati[n]      pesi: byte c -> corsia c%16, indirizzo a + c/16                       -> 'k'
//   'B' a24 n24 dati[n]      bias int32: byte c -> canale a + c/4                                  -> 'k'
//   'M' a24 n24 dati[n]      mult int32 (Q31): byte c -> canale a + c/4                            -> 'k'
//   'S' a24 n24 dati[n]      shift int8: byte c -> canale a + c                                    -> 'k'
//   'C' a24 n24 dati[n]      configurazione: byte c -> cfg[a + c] (0..63)                          -> 'k'
//   'I' x[in0]               inferenza (int8)                       -> y[out dell'ultimo layer] cicli32
// Configurazione del layer l (16 byte da cfg[16*l], fino a 4 layer):
//   0-1 in, 2-3 out, 4-5 passate (=ceil(out/16)), 6 zin (int8), 7 zout (int8), 8 relu, 9 ultimo,
//   10-11 offset pesi (indirizzo di corsia), 12-13 offset canale (bias/mult/shift)
module eng #(
    parameter integer DIV = 25,          // 50 MHz / 2 Mbaud
    parameter integer WD  = 20480        // byte di pesi per corsia
) (
    input  wire       clk,
    input  wire       uart_rx,
    output wire       uart_tx,
    output wire [3:0] led
);
    localparam integer ACT = 1024, CH = 2048;
    localparam [15:0] WD16 = WD, ACT16 = ACT, CH16 = CH;

    // ---------------------------------------------------------------- UART RX
    reg [2:0] rxs = 3'b111;
    always @(posedge clk) rxs <= {rxs[1:0], uart_rx};
    wire rxd = rxs[2];
    reg [15:0] rx_cnt = 0; reg [3:0] rx_bit = 0; reg rx_busy = 0;
    reg [7:0] rx_sh = 0; reg [7:0] rx_data = 0; reg rx_valid = 0;
    always @(posedge clk) begin
        rx_valid <= 0;
        if (!rx_busy) begin
            if (!rxd) begin rx_busy <= 1; rx_cnt <= DIV/2; rx_bit <= 0; end
        end else if (rx_cnt != 0) rx_cnt <= rx_cnt - 1;
        else begin
            rx_cnt <= DIV - 1;
            if (rx_bit == 0) begin if (rxd) rx_busy <= 0; else rx_bit <= 1; end
            else if (rx_bit <= 8) begin rx_sh <= {rxd, rx_sh[7:1]}; rx_bit <= rx_bit + 1; end
            else begin rx_busy <= 0; if (rxd) begin rx_data <= rx_sh; rx_valid <= 1; end end
        end
    end

    // ---------------------------------------------------------------- UART TX
    reg [15:0] tx_cnt = 0; reg [3:0] tx_bit = 0; reg [9:0] tx_sh = 10'h3ff; reg tx_busy = 0;
    reg [7:0] tx_data = 0; reg tx_start = 0;
    assign uart_tx = tx_sh[0];
    always @(posedge clk) begin
        if (!tx_busy) begin
            if (tx_start) begin tx_sh <= {1'b1, tx_data, 1'b0}; tx_busy <= 1; tx_cnt <= DIV - 1; tx_bit <= 0; end
        end else if (tx_cnt != 0) tx_cnt <= tx_cnt - 1;
        else begin
            tx_cnt <= DIV - 1; tx_sh <= {1'b1, tx_sh[9:1]};
            if (tx_bit == 9) tx_busy <= 0; else tx_bit <= tx_bit + 1;
        end
    end

    // ---------------------------------------------------------------- memorie per canale (byte separati)
    reg  [10:0] c_waddr = 0; reg [31:0] c_wdata = 0; reg cb_we = 0, cm_we = 0, cs_we = 0;
    reg  [10:0] c_raddr = 0;
    reg  [7:0] bm0 [0:CH-1]; reg [7:0] bm1 [0:CH-1]; reg [7:0] bm2 [0:CH-1]; reg [7:0] bm3 [0:CH-1];
    reg  [7:0] mm0 [0:CH-1]; reg [7:0] mm1 [0:CH-1]; reg [7:0] mm2 [0:CH-1]; reg [7:0] mm3 [0:CH-1];
    reg  [7:0] smem [0:CH-1];
    reg  [31:0] b_rd = 0, m_rd = 0; reg [7:0] s_rd = 0;
    always @(posedge clk) begin if (cb_we) bm0[c_waddr] <= c_wdata[7:0];   b_rd[7:0]   <= bm0[c_raddr]; end
    always @(posedge clk) begin if (cb_we) bm1[c_waddr] <= c_wdata[15:8];  b_rd[15:8]  <= bm1[c_raddr]; end
    always @(posedge clk) begin if (cb_we) bm2[c_waddr] <= c_wdata[23:16]; b_rd[23:16] <= bm2[c_raddr]; end
    always @(posedge clk) begin if (cb_we) bm3[c_waddr] <= c_wdata[31:24]; b_rd[31:24] <= bm3[c_raddr]; end
    always @(posedge clk) begin if (cm_we) mm0[c_waddr] <= c_wdata[7:0];   m_rd[7:0]   <= mm0[c_raddr]; end
    always @(posedge clk) begin if (cm_we) mm1[c_waddr] <= c_wdata[15:8];  m_rd[15:8]  <= mm1[c_raddr]; end
    always @(posedge clk) begin if (cm_we) mm2[c_waddr] <= c_wdata[23:16]; m_rd[23:16] <= mm2[c_raddr]; end
    always @(posedge clk) begin if (cm_we) mm3[c_waddr] <= c_wdata[31:24]; m_rd[31:24] <= mm3[c_raddr]; end
    always @(posedge clk) begin if (cs_we) smem[c_waddr] <= c_wdata[7:0];  s_rd        <= smem[c_raddr]; end

    // ---------------------------------------------------------------- buffer delle attivazioni A e B
    reg  [9:0] x_raddr_mac = 0, x_raddr_par = 0;
    reg        busy_c = 0;                                       // il calcolo usa la porta di lettura
    wire [9:0] x_raddr = busy_c ? x_raddr_mac : x_raddr_par;
    reg  [7:0] amem [0:ACT-1]; reg [7:0] bmem [0:ACT-1];
    reg  [7:0] xa_rd = 0, xb_rd = 0;
    reg        q_wa = 0, q_wb = 0; reg [9:0] q_waddr = 0; reg [7:0] q_wdata = 0;   // riquantizzazione
    reg        in_we = 0; reg [9:0] in_addr = 0; reg [7:0] in_data = 0;          // osservazione (parser)
    always @(posedge clk) begin
        if (q_wa) amem[q_waddr] <= q_wdata; else if (in_we) amem[in_addr] <= in_data;
        xa_rd <= amem[x_raddr];
    end
    always @(posedge clk) begin if (q_wb) bmem[q_waddr] <= q_wdata; xb_rd <= bmem[x_raddr]; end

    // ---------------------------------------------------------------- configurazione
    reg [7:0] cfg [0:63];
    reg [5:0] g_waddr = 0; reg [7:0] g_wdata = 0; reg g_we = 0;
    always @(posedge clk) if (g_we) cfg[g_waddr] <= g_wdata;
    integer z;
    initial for (z = 0; z < 64; z = z + 1) cfg[z] = 0;

    // ---------------------------------------------------------------- corsie MAC
    reg  [14:0]  w_waddr = 0; reg [7:0] w_wdata = 0; reg [15:0] w_we = 0;
    reg  [14:0]  w_raddr = 0;
    reg          mac_en1 = 0, mac_en2 = 0, mac_en3 = 0;  // indirizzo -> BRAM -> registro -> MAC
    reg          acc_clr = 0, sh_load = 0;
    reg          src_b = 0;
    reg  signed [8:0] zx = 0;
    wire signed [7:0] x_cur = src_b ? xb_rd : xa_rd;
    reg  signed [9:0] xdiff = 0;
    always @(posedge clk) xdiff <= {{2{x_cur[7]}}, x_cur} - {zx[8], zx};
    wire [511:0] sh_flat;
    genvar g;
    generate for (g = 0; g < 16; g = g + 1) begin : lane
        reg [7:0] mem [0:WD-1];
        reg [7:0] rd = 0;
        reg signed [7:0] wr = 0;
        reg signed [31:0] acc = 0, shd = 0;
        always @(posedge clk) begin
            if (w_we[g]) mem[w_waddr] <= w_wdata;
            rd <= mem[w_raddr];
        end
        always @(posedge clk) begin
            wr <= rd;
            if (sh_load) shd <= acc;
            if (acc_clr) acc <= 0;
            else if (mac_en3) acc <= acc + xdiff * wr;
        end
        assign sh_flat[g*32 +: 32] = shd;
    end endgenerate

    // ---------------------------------------------------------------- riquantizzazione (unita' separata)
    localparam Q_IDLE = 0, Q_A = 1, Q_B = 2, Q_C = 3, Q_D = 4, Q_E = 5, Q_M = 6, Q_F = 7, Q_G = 8, Q_H = 9,
               Q_I = 10, Q_J = 11, Q_K = 12;
    reg [3:0]  qst = Q_IDLE;
    reg        q_start = 0, q_busy = 0;
    reg [9:0]  q_base = 0, qp_base = 0; reg [4:0] q_cnt = 0, qp_cnt = 0; reg [10:0] q_ch = 0, qp_ch = 0;
    reg        q_dst = 0, qp_dst = 0, q_relu = 0, qp_relu = 0;
    reg signed [8:0] q_zy = 0, qp_zy = 0;
    reg [4:0]  k = 0; reg [1:0] d = 0;
    reg signed [31:0] av = 0, a32 = 0, xs = 0, mv = 0, hi32 = 0, vv = 0;
    reg signed [7:0]  shv = 0;
    reg [4:0]  right = 0;
    reg        sgn = 0, sat = 0;
    reg [31:0] ax = 0, am = 0;
    reg [63:0] P = 0;
    reg signed [64:0] ab = 0, tt = 0;
    reg signed [33:0] yy;
    reg signed [7:0]  q8 = 0;
    wire [31:0] sh_k = sh_flat[k[3:0]*32 +: 32];
    reg [31:0] mask; reg [31:0] remv, thr; reg signed [31:0] hs;
    always @(posedge clk) begin
        q_wa <= 0; q_wb <= 0;
        case (qst)
        Q_IDLE: if (q_start) begin
            q_busy <= 1; k <= 0;
            qp_base <= q_base; qp_cnt <= q_cnt; qp_ch <= q_ch; qp_dst <= q_dst; qp_relu <= q_relu; qp_zy <= q_zy;
            qst <= Q_A;
        end
        Q_A: begin
            if (k == qp_cnt) begin q_busy <= 0; qst <= Q_IDLE; end
            else begin av <= sh_k; c_raddr <= qp_ch + k; qst <= Q_B; end
        end
        Q_B: qst <= Q_C;                                        // lettura bias/mult/shift
        Q_C: begin a32 <= av + b_rd; mv <= m_rd; shv <= s_rd; qst <= Q_D; end
        Q_D: begin
            xs <= (shv > 0) ? (a32 <<< shv[4:0]) : a32;
            right <= (shv < 0) ? ((shv < -31) ? 5'd31 : -shv[4:0]) : 5'd0;
            qst <= Q_E;
        end
        Q_E: begin
            sgn <= xs[31] ^ mv[31];
            sat <= (xs == 32'sh80000000) && (mv == 32'sh80000000);
            ax <= xs[31] ? -xs : xs;                            // |INT_MIN| = 2^31 come unsigned
            am <= mv[31] ? -mv : mv;
            P <= 0; d <= 0; qst <= Q_M;
        end
        Q_M: begin                                              // P += ax * am[8d+7:8d] << 8d
            P <= P + ({24'd0, ax} * {56'd0, am[d*8 +: 8]} << (d*8));
            d <= d + 1;
            if (d == 3) qst <= Q_F;
        end
        Q_F: begin
            ab = sgn ? -$signed({1'b0, P}) : $signed({1'b0, P});
            tt <= ab + ((ab >= 0) ? 65'sd1073741824 : (65'sd1 - 65'sd1073741824));
            qst <= Q_G;
        end
        Q_G: begin                                              // divisione per 2^31 troncata verso zero
            if (sat) hi32 <= 32'sh7fffffff;
            else if (tt >= 0) hi32 <= tt[62:31];
            else hi32 <= -((-tt) >>> 31);
            qst <= Q_H;
        end
        Q_H: begin                                              // RoundingDivideByPOT
            mask = (right == 0) ? 32'd0 : ((32'd1 << right) - 32'd1);
            remv = hi32 & mask;
            thr  = (mask >> 1) + {31'd0, hi32[31]};
            hs   = hi32 >>> right;
            vv <= hs + ((remv > thr) ? 32'sd1 : 32'sd0);
            qst <= Q_I;
        end
        Q_I: begin
            yy = {{2{vv[31]}}, vv} + {{25{qp_zy[8]}}, qp_zy};
            if (yy > 127) q8 <= 8'sd127;
            else if (qp_relu && yy < qp_zy) q8 <= qp_zy[7:0];
            else if (yy < -128) q8 <= -8'sd128;
            else q8 <= yy[7:0];
            qst <= Q_J;
        end
        Q_J: begin
            q_waddr <= qp_base + k; q_wdata <= q8;
            if (qp_dst) q_wb <= 1; else q_wa <= 1;
            k <= k + 1; qst <= Q_A;
        end
        default: qst <= Q_IDLE;
        endcase
    end

    // ---------------------------------------------------------------- sequenza dei layer
    localparam C_IDLE = 0, C_LCFG = 1, C_CLR = 2, C_MAC = 3, C_DRAIN = 4, C_WAITQ = 5, C_WAITL = 6, C_FIN = 7;
    reg [2:0]  cst = C_IDLE;
    reg        start = 0, done = 0;
    reg [1:0]  layer = 0;
    reg [15:0] in_d = 0, out_d = 0, passes = 0, pass = 0, ii = 0;
    reg [15:0] rem_out;
    reg signed [8:0] zy = 0;
    reg        relu = 0, last = 0;
    reg [14:0] wptr = 0; reg [10:0] coff = 0;
    reg [2:0]  drain = 0;
    reg [31:0] cycles = 0;
    reg [15:0] res_len = 0; reg res_src = 0;
    wire [5:0] lb = {layer, 4'b0000};
    always @(posedge clk) begin
        acc_clr <= 0; sh_load <= 0; q_start <= 0; done <= 0;
        mac_en1 <= 0; mac_en2 <= mac_en1; mac_en3 <= mac_en2;
        if (cst != C_IDLE) cycles <= cycles + 1;
        case (cst)
        C_IDLE: if (start) begin cycles <= 0; layer <= 0; src_b <= 0; busy_c <= 1; cst <= C_LCFG; end
        C_LCFG: begin
            in_d <= {cfg[lb+1], cfg[lb+0]}; out_d <= {cfg[lb+3], cfg[lb+2]}; passes <= {cfg[lb+5], cfg[lb+4]};
            zx <= {cfg[lb+6][7], cfg[lb+6]}; zy <= {cfg[lb+7][7], cfg[lb+7]};
            relu <= cfg[lb+8][0]; last <= cfg[lb+9][0];
            wptr <= {cfg[lb+11][6:0], cfg[lb+10]}; coff <= {cfg[lb+13][2:0], cfg[lb+12]};
            pass <= 0; cst <= C_CLR;
        end
        C_CLR: begin acc_clr <= 1; ii <= 0; cst <= C_MAC; end
        C_MAC: begin                                            // un ingresso per ciclo su tutte le corsie
            x_raddr_mac <= ii[9:0]; w_raddr <= wptr; wptr <= wptr + 1; mac_en1 <= 1;
            ii <= ii + 1;
            if (ii == in_d - 1) begin drain <= 0; cst <= C_DRAIN; end
        end
        C_DRAIN: begin drain <= drain + 1; if (drain == 4) cst <= C_WAITQ; end
        C_WAITQ: if (!q_busy && !q_start) begin
            rem_out = out_d - {pass[11:0], 4'b0000};
            sh_load <= 1; q_start <= 1;
            q_base <= {pass[5:0], 4'b0000}; q_cnt <= (rem_out > 16) ? 5'd16 : rem_out[4:0];
            q_ch <= coff + {pass[6:0], 4'b0000}; q_dst <= ~src_b; q_relu <= relu; q_zy <= zy;
            if (pass + 1 < passes) begin pass <= pass + 1; cst <= C_CLR; end
            else cst <= C_WAITL;
        end
        C_WAITL: if (!q_busy && !q_start) begin
            if (last) cst <= C_FIN;
            else begin layer <= layer + 1; src_b <= ~src_b; cst <= C_LCFG; end
        end
        C_FIN: begin res_len <= out_d; res_src <= ~src_b; done <= 1; busy_c <= 0; cst <= C_IDLE; end
        default: cst <= C_IDLE;
        endcase
    end

    // ---------------------------------------------------------------- parser dei comandi
    localparam P_CMD = 0, P_HDR = 1, P_DATA = 2, P_IN = 3, P_RUN = 4, P_SEND = 5, P_TXW = 6,
               P_OA = 7, P_OB = 8, P_OC = 9, P_OT = 10, P_OW = 11;
    reg [3:0]  pst = P_CMD;
    reg [7:0]  cmd = 0;
    reg [2:0]  hcnt = 0; reg [23:0] haddr = 0, hlen = 0, dcnt = 0;
    reg [31:0] word = 0;
    reg [7:0]  obuf [0:8]; reg [3:0] olen = 0, optr = 0;
    reg [15:0] ocnt = 0;
    wire [15:0] in0 = {cfg[1], cfg[0]};
    wire [23:0] dw = dcnt >> 2;
    always @(posedge clk) begin
        w_we <= 0; cb_we <= 0; cm_we <= 0; cs_we <= 0; g_we <= 0; tx_start <= 0; start <= 0; in_we <= 0;
        case (pst)
        P_CMD: if (rx_valid) begin
            cmd <= rx_data; hcnt <= 0; dcnt <= 0; optr <= 0;
            case (rx_data)
            "P": begin
                obuf[0] <= "K"; obuf[1] <= 8'd2; obuf[2] <= 8'd16;
                obuf[3] <= WD16[7:0]; obuf[4] <= WD16[15:8]; obuf[5] <= ACT16[7:0]; obuf[6] <= ACT16[15:8];
                obuf[7] <= CH16[7:0]; obuf[8] <= CH16[15:8]; olen <= 9; pst <= P_SEND;
            end
            "W", "B", "M", "S", "C": pst <= P_HDR;
            "I": pst <= P_IN;
            default: ;
            endcase
        end
        P_HDR: if (rx_valid) begin
            case (hcnt)
            0: haddr[7:0] <= rx_data; 1: haddr[15:8] <= rx_data; 2: haddr[23:16] <= rx_data;
            3: hlen[7:0]  <= rx_data; 4: hlen[15:8]  <= rx_data; 5: hlen[23:16]  <= rx_data;
            endcase
            hcnt <= hcnt + 1;
            if (hcnt == 5) begin
                if ({rx_data, hlen[15:0]} == 0) begin obuf[0] <= "k"; olen <= 1; pst <= P_SEND; end
                else pst <= P_DATA;
            end
        end
        P_DATA: if (rx_valid) begin
            case (cmd)
            "W": begin w_waddr <= haddr[14:0] + dcnt[18:4]; w_wdata <= rx_data; w_we <= 16'd1 << dcnt[3:0]; end
            "B", "M": begin
                word <= {rx_data, word[31:8]};
                if (dcnt[1:0] == 3) begin
                    c_waddr <= haddr[10:0] + dw[10:0]; c_wdata <= {rx_data, word[31:8]};
                    if (cmd == "B") cb_we <= 1; else cm_we <= 1;
                end
            end
            "S": begin c_waddr <= haddr[10:0] + dcnt[10:0]; c_wdata <= {24'd0, rx_data}; cs_we <= 1; end
            "C": begin g_waddr <= haddr[5:0] + dcnt[5:0]; g_wdata <= rx_data; g_we <= 1; end
            endcase
            dcnt <= dcnt + 1;
            if (dcnt + 1 == hlen) begin obuf[0] <= "k"; olen <= 1; pst <= P_SEND; end
        end
        P_IN: if (rx_valid) begin
            in_we <= 1; in_addr <= dcnt[9:0]; in_data <= rx_data;
            dcnt <= dcnt + 1;
            if (dcnt + 1 == {8'd0, in0}) pst <= P_RUN;
        end
        P_RUN: begin
            if (!start && !busy_c && dcnt != 0) begin start <= 1; dcnt <= 0; end   // avvio (dopo l'ultima scrittura)
            if (done) begin ocnt <= 0; pst <= P_OA; end
        end
        P_OA: if (ocnt == res_len) begin
            obuf[0] <= cycles[7:0]; obuf[1] <= cycles[15:8]; obuf[2] <= cycles[23:16]; obuf[3] <= cycles[31:24];
            olen <= 4; optr <= 0; pst <= P_SEND;
        end else begin x_raddr_par <= ocnt[9:0]; pst <= P_OB; end
        P_OB: pst <= P_OC;                                      // lettura del buffer
        P_OC: begin tx_data <= res_src ? xb_rd : xa_rd; pst <= P_OT; end
        P_OT: if (!tx_busy && !tx_start) begin tx_start <= 1; pst <= P_OW; end
        P_OW: if (tx_busy) begin ocnt <= ocnt + 1; pst <= P_OA; end
        P_SEND: if (optr == olen) pst <= P_CMD;
                else if (!tx_busy && !tx_start) begin tx_data <= obuf[optr]; tx_start <= 1; optr <= optr + 1; pst <= P_TXW; end
        P_TXW: if (tx_busy) pst <= P_SEND;
        default: pst <= P_CMD;
        endcase
    end

    // ---------------------------------------------------------------- LED
    reg [25:0] hb = 0;
    always @(posedge clk) hb <= hb + 1;
    assign led = {q_busy, busy_c, pst != P_CMD, hb[25]};
endmodule
