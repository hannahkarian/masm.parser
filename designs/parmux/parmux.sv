// Test design for PARMUX: `case` statements.
// Yosys turns a `case` into a `$pmux` cell, which the frontend writes as
// `PARMUX rd, c1 ? v1, c2 ? v2, ..., default;`, the first instruction with a
// variable number of operands. The three `case`s here give PARMUXes with constant,
// wire and mixed choices:
//   state  a small state machine (the usual place for a `case`)
//   out    several values per item (`3'd1, 3'd2:`) and computed choices
//   dec    a `casez` with don't-care bits (a priority decoder)
// `a` is a counter that drives all three; every result is a register, so EQY gets
// one named signal per PARMUX. As in slice.sv, the $finish condition reads every bit
// of every result (Yosys deletes bits nothing reads).
//
// The $finish is needed to get any MASM at all, and the guard is `EQY`, not
// `SYNTHESIS`; see alu.sv.
module Main (input wire clock);

    reg [7:0] a = 8'd3;
    reg [1:0] state = 2'd0;
    reg [7:0] out = 0;
    reg [3:0] dec = 0;

    always @(posedge clock) begin
        a <= a + 8'd5;

        case (state)
            2'd0: state <= 2'd1;
            2'd1: state <= a[0] ? 2'd2 : 2'd1;
            2'd2: state <= 2'd3;
            default: state <= 2'd0;
        endcase

        case (a[2:0])
            3'd0: out <= a;
            3'd1, 3'd2: out <= a + 8'd1;
            3'd5: out <= {a[3:0], a[7:4]};
            default: out <= 8'hA5;
        endcase

        casez (a[7:4])
            4'b1???: dec <= 4'd8;
            4'b01??: dec <= 4'd4;
            4'b001?: dec <= 4'd2;
            default: dec <= 4'd1;
        endcase
    `ifndef EQY
        if ((out ^ {dec, dec}) == 8'h3c && state == 2'd3)
            $finish;
    `endif
    end
endmodule
