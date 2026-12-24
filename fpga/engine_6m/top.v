// LD11 engine, fast link: 100 MHz -> PLL (VCO 960 MHz) -> 48 MHz. UART at 6 Mbaud: DIV = 8, exact on both sides
// (48 MHz / 8 and the FT2232H's 12 MHz / 2). Same engine (eng.v) as mlp_ld11, which runs at 50 MHz and 2 Mbaud.
module top (input wire clk, input wire uart_rx, output wire uart_tx, output wire [3:0] led);
    wire fb, clk48_u, clk48, locked;
    PLLE2_BASE #(.CLKIN1_PERIOD(10.0), .CLKFBOUT_MULT(48), .DIVCLK_DIVIDE(5), .CLKOUT0_DIVIDE(20)) pll (
        .CLKIN1(clk), .CLKFBIN(fb), .CLKFBOUT(fb), .CLKOUT0(clk48_u), .LOCKED(locked), .RST(1'b0), .PWRDWN(1'b0));
    BUFG bg (.I(clk48_u), .O(clk48));
    eng #(.DIV(8)) u (.clk(clk48), .uart_rx(uart_rx), .uart_tx(uart_tx), .led(led));
endmodule
