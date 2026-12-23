// 100 MHz -> PLL -> 50 MHz. UART a 2 Mbaud: DIV = 25 (divisore esatto anche per l'FT2232H: 12 MHz / 6).
module top (input wire clk, input wire uart_rx, output wire uart_tx, output wire [3:0] led);
    wire fb, clk50_u, clk50, locked;
    PLLE2_BASE #(.CLKIN1_PERIOD(10.0), .CLKFBOUT_MULT(10), .DIVCLK_DIVIDE(1), .CLKOUT0_DIVIDE(20)) pll (
        .CLKIN1(clk), .CLKFBIN(fb), .CLKFBOUT(fb), .CLKOUT0(clk50_u), .LOCKED(locked), .RST(1'b0), .PWRDWN(1'b0));
    BUFG bg (.I(clk50_u), .O(clk50));
    eng #(.DIV(25)) u (.clk(clk50), .uart_rx(uart_rx), .uart_tx(uart_tx), .led(led));
endmodule
