// Test design for memories: `.mem`, LLD (load) and LST (store).
// The frontend turns `mem` into one `.mem` with a @MEMBLOCK (original name and size)
// and a @MEMINIT (the initial contents, written to a .hex file), and every read and
// write of it into an LLD or LST. There is no byte enable in MASM, so the write to
// the low byte of a word becomes a load of the whole word, some bit operations,
// and a store of the result.
//
// The loaded word `data` feeds the $finish condition: without that, nothing reads
// the memory and Yosys deletes it. The $finish is needed to get any MASM at all,
// and the guard is `EQY`, not `SYNTHESIS`; see alu.sv.
module Main (input wire clock);

    reg [15:0] mem [0:15];     // 16 words of 16 bits
    reg [3:0]  addr = 4'd0;    // walks through every word
    reg [7:0]  cycle = 8'd0;
    reg [15:0] data = 16'd0;   // the word read in the last cycle

    integer i;
    initial
        for (i = 0; i < 16; i = i + 1)
            mem[i] = 16'h1000 + i * 7;   // initial contents -> @MEMINIT

    always @(posedge clock) begin
        cycle <= cycle + 8'd1;
        addr  <= addr + 4'd1;

        data <= mem[addr];                        // read            -> LLD
        mem[addr] <= data + 16'd3;                // full-word write -> LST, always
        if (cycle[0])
            mem[addr + 4'd1][7:0] <= cycle;       // byte write      -> LLD + LST with a predicate
    `ifndef EQY
        if (cycle == 8'd200 || data == 16'hbeef)
            $finish;
    `endif
    end
endmodule
