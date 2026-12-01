// Test design for SLICE: bit-selects, part-selects and concatenations.
// The frontend writes `SLICE rd, rs, offset, length` for every select of part of a
// wire, and builds a concatenation out of PADZERO, SLL and OR, so this design needs
// SLICE together with the instructions that were already supported.
// `a` and `b` are two counters with different steps; every result is stored in its
// own register, which gives EQY one named signal per select to compare. No two
// results may be the same bits (Yosys would merge their registers), and the $finish
// condition reads every bit of every result (Yosys deletes bits nothing reads).
//
// The $finish is needed to get any MASM at all, and the guard is `EQY`, not
// `SYNTHESIS`; see alu.sv.
module Main (input wire clock);

    reg [7:0] a = 8'd3;
    reg [3:0] b = 4'd5;

    reg [3:0] high = 0;   // a[7:4]               part-select at the top
    reg [2:0] mid = 0;    // a[5:3]               part-select in the middle
    reg bit2 = 0;         // a[2]                 single bit
    reg [7:0] rotr = 0;   // {a[1:0], a[7:2]}     rotate right by two
    reg [7:0] rot = 0;    // {a[6:0], a[7]}       rotate left by one
    reg [5:0] mix = 0;    // {b[2:1], a[6:3]}     bits of two signals
    reg [3:0] sum = 0;    // a[3:0] + b           a slice used by an ALU operation

    always @(posedge clock) begin
        a <= a + 8'd7;
        b <= b + 4'd3;

        high <= a[7:4];
        mid  <= a[5:3];
        bit2 <= a[2];
        rotr <= {a[1:0], a[7:2]};
        rot  <= {a[6:0], a[7]};
        mix  <= {b[2:1], a[6:3]};
        sum  <= a[3:0] + b;
    `ifndef EQY
        if ((rotr ^ rot ^ {2'b00, mix} ^ {high, sum}) == 8'h5a && bit2 && mid == 3'd5)
            $finish;
    `endif
    end
endmodule
