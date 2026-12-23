// Testbench: sends stim.hex over the UART (small DIV) and writes the received bytes to resp.hex.
// stim.hex contains whole commands: 'P' (expects 9 bytes), 'W'/'B'/'M'/'S'/'C' a24 n24 data (expects 'k'),
// 'I' x[IN0] (expects NOUT+4 bytes). IN0/NOUT are given as plusargs (+IN0=64 +NOUT=16).
`timescale 1ns/1ps
module tb;
    localparam DIV = 8;
    reg clk = 0; always #5 clk = ~clk;
    reg rx = 1; wire tx; wire [3:0] led;
    eng #(.DIV(DIV)) dut (.clk(clk), .uart_rx(rx), .uart_tx(tx), .led(led));
    reg [7:0] stim [0:(1<<20)-1]; integer n, fo, i, k, nrx;
    task send(input [7:0] b); integer q; begin
        rx = 0; repeat (DIV) @(posedge clk);
        for (q = 0; q < 8; q = q + 1) begin rx = b[q]; repeat (DIV) @(posedge clk); end
        rx = 1; repeat (DIV) @(posedge clk);
    end endtask
    reg [7:0] rb; integer q2;
    initial begin
        nrx = 0;
        forever begin
            @(negedge tx); repeat (DIV/2) @(posedge clk);
            for (q2 = 0; q2 < 8; q2 = q2 + 1) begin repeat (DIV) @(posedge clk); rb[q2] = tx; end
            repeat (DIV) @(posedge clk);
            $fwrite(fo, "%02x\n", rb); nrx = nrx + 1;
        end
    end
    task wait_rx(input integer cnt); integer t0; begin
        t0 = nrx; while (nrx < t0 + cnt) @(posedge clk);
    end endtask
    integer len, c, in0, nout, ninf;
    initial begin
        if (!$value$plusargs("IN0=%d", in0)) in0 = 64;
        if (!$value$plusargs("NOUT=%d", nout)) nout = 16;
        fo = $fopen("resp.hex", "w");
        for (i = 0; i < (1<<20); i = i + 1) stim[i] = 8'hxx;
        $readmemh("stim.hex", stim);
        n = 0; while (stim[n] !== 8'hxx) n = n + 1;
        repeat (20) @(posedge clk);
        i = 0; ninf = 0;
        while (i < n) begin
            c = stim[i];
            if (c == "P") begin send(stim[i]); i = i + 1; wait_rx(9); end
            else if (c == "I") begin
                for (k = 0; k <= in0; k = k + 1) send(stim[i + k]);
                i = i + 1 + in0; wait_rx(nout + 4); ninf = ninf + 1;
            end else begin
                len = stim[i + 4] | (stim[i + 5] << 8) | (stim[i + 6] << 16);
                for (k = 0; k < 7 + len; k = k + 1) send(stim[i + k]);
                i = i + 7 + len; wait_rx(1);
            end
        end
        repeat (50) @(posedge clk);
        $display("done: %0d inferences, %0d bytes received", ninf, nrx);
        $fclose(fo); $finish;
    end
endmodule
