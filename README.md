# masm_parser

A Rust proof of concept that reads **Manticore netlist assembly (MASM)**, stores it
in Rust data structures, and writes it back out as **Verilog**. The generated Verilog
is then compared with the original design using **Logic Equivalence Checking (EQY)**
to show that nothing was lost on the way.

Internship project at QBayLogic (Helios / Manticore), Saxion University of Applied Sciences.
Based on [ManticoreRTL](https://github.com/ManticoreRTL) and the paper
*Manticore: Hardware-Accelerated RTL Simulation with Static Bulk-Synchronous Parallelism*.

## The roundtrip

```
stepper.sv ──(Manticore Yosys frontend)──► stepper.masm
                                              │
                                              │  masm.lalrpop   parse text → AST
                                              ▼
                                         ast.rs types (Program, Def, Instruction)
                                              │
                                              │  verilog.rs     check + print
                                              ▼
                                         stepper_generated.sv
                                              │
stepper.sv ◄────────── EQY (stepper.eqy) ─────┘   are they equivalent?
```

## Running it

### Everything in one command: `verify`

Give it the Verilog design (one or more files); it does the whole roundtrip:

```sh
cargo run -- verify designs/alu/alu.sv
cargo run -- verify top.sv counter.sv --out build/my_design
```

| Step | Done by | Writes (in `--out`, default `build/verify/<first file>/`) |
|------|---------|------------------------|
| 1. Verilog → MASM | `hana-manticore` (git dependency) runs `v2masmyosys` | `main.masm` |
| 2. Find the top module and its clock input | a Yosys query (`select -write A:top/i:*`) | `design_ports.txt` |
| 3. MASM → Verilog | this crate, module and clock named like the original | `main_generated.sv` |
| 4. EQY, original vs generated: must PASS with at least 1 partition | `eqy` | `main.eqy`, `eqy.log` |
| 5. EQY on a copy with every register update inverted (an XOR with all ones, added to the MASM program): must FAIL | `eqy` | `main_mutant.sv`, `mutant.eqy`, `mutant_eqy.log` |

It ends with `RESULT: PASS` (exit code 0) or `RESULT: NOT VERIFIED` and the reasons.
Step 5 is the automatic version of the broken copies in `scripts/eqy_check.sh`: if a
design whose registers are all wrong also passes, EQY is not comparing anything.
`--no-mutant` skips it.

The frontend is found the same way as in hana-manticore: `$MANTICORE_YOSYS_FRONTEND`,
or `v2masmyosys` on the `PATH`. `eqy` must be on the `PATH`. Rules for the design:
see "Writing a new test design" below and the Limitations.

### Step by step

**1. Verilog → MASM** with the Manticore Yosys fork (`v2masmyosys`, built from
[manticore-frontend](https://github.com/ManticoreRTL/manticore-frontend)). The passes run
in this order: `read_verilog -sv -masm`, `hierarchy`, `proc`, the `opt`/`memory_*`
preparation passes, `flatten`, the `manticore_*` lowering passes, and finally
`manticore_writer`, which writes the `.masm` file.

**2. MASM → Verilog** with this project:

```sh
cargo run -- designs/stepper/stepper.masm designs/stepper/stepper_generated.sv
cargo run -- some.masm                  # without an output file: writes generated.sv in the current directory
```

To see what the parser made of a MASM file, without the checks and without writing
Verilog (this also works for memories):

```sh
cargo run -- parse designs/mem/mem.masm
```

It prints, per process, every def and every instruction on one line, as stored in
the `ast.rs` types, and then the `@DEBUGSYMBOL` names. A parse error is reported the
same way as below.

Errors (undeclared names, a signal assigned twice, ...) stop the program; width
mismatches are printed as warnings and generation continues. A program with a memory
is parsed, but then stops with an error (see "Memories" below).

**3. Equivalence check**:

```sh
cd designs/stepper && eqy -f stepper.eqy   # [gold] = stepper.sv, [gate] = stepper_generated.sv
```

The same works for the other designs: `alu`, `shift`, `shift_widths`, `slice` and `parmux`.

**4. Full check (recommended)** — runs EQY on the real design *and* on broken copies:

```sh
cargo test                     # unit tests
scripts/eqy_check.sh           # EQY on every design: real designs must PASS, 33 broken copies must FAIL
scripts/sim_check.sh           # Icarus Verilog: same trace and same $finish time
```

## How the EQY check works (and why it used to pass for nothing)

`Main` has no output ports. Yosys' `prep` removes every cell whose result nobody can
see, so in the first version **both designs became empty modules** after `prep`
(`gold.il` contained only the `clock` port), EQY made **0 partitions**, and reported
"Successfully proved designs equivalent". Any `stepper_generated.sv`, also a wrong one, passed.

The fix gives EQY something to compare, using the original names that the Manticore
frontend already writes into the MASM:

1. `@DEBUGSYMBOL [ symbol = "total" ]` before `.wire ys_w3 4` says that `ys_w3` is
   `total` in `stepper.sv`. `build_program` attaches it to that def, and the generator
   prints `(* keep *) wire [3:0] total = ys_w3;`.
2. In `stepper.eqy` the gold design marks its own named wires `keep`
   (`setattr -set keep 1 w:* w:$* %d` = all wires except auto-generated `$...` ones).
3. Both sides now have kept wires `step` and `total`. EQY matches them by name and
   makes one partition per signal (`Main.step`, `Main.total`): it proves that the
   next-state logic of each register is the same in both designs.
4. The partitions contain registers, so the `sat` strategy (Yosys `sat -tempinduct`,
   no external solver needed) is used.

**Always check that a PASS means something.** `scripts/eqy_check.sh` checks that
`partition.list` is not empty and runs EQY on broken copies of `stepper_generated.sv`
(`+` → `-`, MUX arms swapped, wrong constants, wrong PADZERO, register not updated,
wrong initial value), of `alu_generated.sv` (each of SUB, MUL, AND, OR, XOR
replaced by another operation, and SUB with its operands swapped), and of
`shift_generated.sv` (SLL and SRL swapped, SLT and SLTS with swapped operands, and
SRA and SLTS without `$signed` or with it on one side only), and of
`shift_widths_generated.sv` (the mixed-width SRL and SLL with a wrong amount or
direction, and a mixed-width SLT with swapped operands), and of
`slice_generated.sv` (a part-select or single bit one position off, a slice inside
a concatenation shifted, a slice of the wrong signal, a wrong slice feeding an
ADD), and of `parmux_generated.sv` (choices swapped, a wrong default, a lost case).
Each must FAIL, and it does.

## Files

| File | What it does |
|------|--------------|
| `src/main.rs` | Entry point: `masm_parser <file.masm>` (parse, check, write Verilog), `masm_parser parse <file.masm>` (parse and print only) or `masm_parser verify ...`. |
| `src/pipeline.rs` | `verify`: frontend ([hana-manticore](https://github.com/hannahkarian/hana-manticore), a Cargo git dependency), top/clock query, generator, EQY config, EQY run and broken-copy check. |
| `src/tests.rs` | Unit tests (`cargo test`). |
| `src/masm.lalrpop` | The grammar. LALRPOP turns it into a Rust parser at build time. |
| `src/ast.rs` | The data types a parsed program is stored in, plus `build_program`. |
| `src/verilog.rs` | `Context` (checks + width table) and the `pp_*` printers that produce Verilog. |
| `.github/workflows/ci.yml` | CI: runs the unit tests and checks that every committed `designs/*/*_generated.sv` is up to date. |
| `build.rs` | Runs LALRPOP before compiling, so the parser is always up to date. |
| `designs/<name>/` | One folder per test design, each with the same four files (below). |
| `designs/<name>/<name>.sv` | The original design (the reference / "gold" design). |
| `designs/<name>/<name>.masm` | Output of the Manticore frontend for `<name>.sv`. |
| `designs/<name>/<name>_generated.sv` | Output of this tool for `<name>.masm` (the "gate" design). |
| `designs/<name>/<name>.eqy` | EQY configuration comparing the two Verilog files. |
| `designs/stepper/tb_stepper.sv` | Testbench for `scripts/sim_check.sh`. |
| `scripts/eqy_check.sh` | EQY on each real design (must PASS) and on broken copies (must FAIL). |
| `scripts/sim_check.sh` | Simulates `stepper.sv` and `stepper_generated.sv` and compares them, incl. `$finish`. |

The test designs:

| Design | Tests |
|--------|-------|
| `stepper` | ADD, SEQ, MUX, PADZERO, MOV, registers, FINISH |
| `alu` | SUB, MUL, AND, OR, XOR |
| `shift` | SLL, SRL, SRA, SLT, SLTS |
| `shift_widths` | SLL, SRL, SLT, SLTS on operands of different widths, as the frontend writes them for sign extension, concatenation and narrow results |
| `slice` | SLICE: part-selects, a single bit, rotations and a concatenation of two signals (built from SLICE, PADZERO, SLL and OR), and a slice used by an ADD |
| `parmux` | PARMUX: three `case` statements (a small state machine, items with several values, a `casez` priority decoder) |

**Writing a new test design.** The `$finish` condition must read every bit of every
result. The frontend narrows a register whose upper bits nothing reads and writes
those bits as constant 0, but EQY keeps them in the gold design, so EQY fails even
though the generator is right.

EQY and simulation work directories (`build/`, and `designs/<name>/<name>/` when
`eqy` is run by hand) are not committed.

Every source file is commented line by line.

## Supported MASM subset

| MASM | Verilog |
|------|---------|
| `.wire w 8` | `wire [7:0] w;` |
| `.const c 4 0b1010` | `localparam [3:0] c = 4'b1010;` |
| `.reg r 8 .input cur 0b0 .output nxt` | `reg [7:0] cur = 8'b0;` + `wire [7:0] nxt;` + `cur <= nxt;` on the clock edge |
| `MOV rd, rs` | `assign rd = rs;` |
| `ADD rd, a, b` | `assign rd = a + b;` |
| `SUB rd, a, b` | `assign rd = a - b;` |
| `MUL rd, a, b` | `assign rd = a * b;` |
| `AND rd, a, b` | `assign rd = a & b;` |
| `OR rd, a, b` | `assign rd = a \| b;` |
| `XOR rd, a, b` | `assign rd = a ^ b;` |
| `SLL rd, a, n` | `assign rd = a << n;` |
| `SRL rd, a, n` | `assign rd = a >> n;` |
| `SRA rd, a, n` | `assign rd = $signed(a) >>> n;` |
| `SEQ rd, a, b` | `assign rd = a == b;` |
| `SLT rd, a, b` | `assign rd = a < b;` |
| `SLTS rd, a, b` | `assign rd = $signed(a) < $signed(b);` |
| `MUX rd, sel, f, t` | `assign rd = sel ? t : f;` (note: MASM lists the *false* value first) |
| `PADZERO rd, rs, w` | `assign rd = {{(w − width(rs)){1'b0}}, rs};` |
| `SLICE rd, rs, 2, 3` | `assign rd = rs[4:2];` (`length` bits from bit `offset` up; `rs[i]` for one bit, plain `rs` for all of it) |
| `PARMUX rd, c1 ? v1, c2 ? v2, d` | `assign rd = c2 ? v2 : c1 ? v1 : d;` (any number of cases, at least one; the *last* case is the outermost, see below) |
| `(0) FINISH c` | `` `ifndef SYNTHESIS `` `always @(*) if (c) $finish;` `` `endif `` |
| `@DEBUGSYMBOL [ symbol = "x" ]` before a def | `(* keep *) wire x = <that def>;` (skipped with a warning if `x` is not a plain identifier or already used) |
| `.mem m 16 256` | none: parsed only, see "Memories" below |
| `(m, 0) LLD rd, m[ addr ]` (or `LD`) | none: parsed only |
| `(m, 1) LST rs, m[ addr ], pred` (or `ST`; `, pred` is optional) | none: parsed only |
| `@MEMBLOCK [ ... ]` and `@MEMINIT [ ... ]` before a `.mem` | none: stored with that memory |
| other annotations, e.g. `@SOURCEINFO [ file = "a.sv:1" ]` | parsed, then ignored (any number of `key = value` pairs, string or integer values; the `[...]` is optional) |

**Numbers** can be decimal (`12`), binary (`0b1100`) or hex (`0xc`). Constants and
register init values can be any width, also over 64 bits; widths, memory capacities, `SLICE`
offsets and the `FINISH` and memory orders must fit in 32 bits, and integer
annotation values in 64 bits.

**Register naming.** A `.reg` has three names. `.input` is the flip-flop's Q (the
value stored now, an *input* to the logic) and `.output` is its D (the value for
the next clock edge, an *output* of the logic). This follows `manticore_writer.cc`.

## Memories (parsed only)

The parser reads memories, but the generator cannot print them yet. This is what the
frontend writes for a memory and a write to one byte of a 16-bit word:

```
@MEMBLOCK [block = "\mem", width = 16, capacity = 16]
@MEMINIT [ file = "/.../Main.mem.hex", width = 16, count = 16]
.mem ys_m32 16 16
...
(ys_m32, 1) LLD ys_w33, ys_m32[ ys_w7 ];
...                                          (replace one byte of ys_w33 -> ys_w41)
(ys_m32, 2) LST ys_w41, ys_m32[ ys_w7 ], ys_w3;
```

- `.mem name width capacity` is stored as `Def::Mem`: `capacity` words of `width` bits,
  together with the `@MEMBLOCK` and `@MEMINIT` before it.
- `LLD` is stored as `Instruction::Load`, `LST` as `Instruction::Store`. `(ys_m32, 1)` is
  the place of the access among all accesses to that memory. The last operand of `LST`
  is the predicate: the write only happens when it is 1.
- `LLD`, `LD`, `LST` and `ST` are reserved words, so a signal cannot have one of these
  names.

`Context::new` stops on a program with a memory, also in `verify` (step 3):

```
error: memory `ys_m32` (.mem): parsed but not implemented yet
```

## Width rules

The twelve ALU operations all look like `OP rd, rs1, rs2`, but their widths follow
different rules. A broken rule is a **warning**: the Verilog is still valid, but the
Scala compiler may reject the MASM or read it differently. The rules come from what
`manticore_writer.cc` writes and what the Scala `UnconstrainedInterpreter` and
`WidthConversionCore` accept.

| Operations | Rule | Why |
|------------|------|-----|
| ADD SUB MUL AND OR XOR | `rd`, `rs1`, `rs2` all the same width | The writer extends both operands to the result width first. |
| SEQ SLT SLTS | `rd` is 1 bit, `rs1` and `rs2` the same width | For SLTS the sign is the top bit of each operand, so the widths must match. |
| SLL SRL | none | The result is `rs1` shifted, then cut to the width of `rd`. The writer relies on this: it takes the sign bit of an N-bit value with `SRL sign(1 bit), x(N bits), N-1`, and shifts by 32-bit constants. `designs/shift_widths` tests these cases. |
| SRA | `rd` and `rs1` the same width | The sign is the top bit of `rs1`; `WidthConversionCore` stops with an error otherwise. |

`SLICE rd, rs, offset, length` must have `rd` exactly `length` bits wide and must
fit inside `rs` (`offset + length <= width of rs`); the writer always slices a chunk
of a wire into a new wire of that width. Otherwise there is a warning, and bits
above the top of `rs` are printed as 0, like the interpreter's
`(rs >> offset) & mask` (a plain Verilog select would give `x`). A length of 0 is
an error, because it has no Verilog form.

`PARMUX rd, c1 ? v1, ..., default` needs 1-bit conditions, and `rd`, every choice
and the default the same width; otherwise there is a warning.

**PARMUX order.** The frontend writes PARMUX for a Yosys `$pmux` cell, which comes
from a `case` statement. Its conditions are meant to be one-hot (at most one is 1),
and for the frontend's output they are: each is a full compare of the `case` value,
even for `casez`. The generator still prints the cases in the one order that is right
when several conditions are 1: the last case outermost, so the last true condition
wins. This is the MUX chain the Scala compiler builds from a PARMUX
(`ParMuxDeconstruction.scala`: the first case wraps the default, each later case
wraps the previous result), and Yosys' `sat` models `$pmux` the same way (checked
with `sat -prove` on a `$pmux` with overlapping selects; first-case-outermost fails).
The Scala interpreter instead stops with an error when two conditions are 1. Note
that Yosys lists the `case` items in reverse, so the first item of the `case`
statement is the last case of the PARMUX.

**Signed operations.** Verilog treats every `wire` as unsigned, so SRA and SLTS
need `$signed`. `>>>` on an unsigned value fills with zeros (it is then just `>>`),
and `<` with only one `$signed` side is still an unsigned comparison. The mutants in
`scripts/eqy_check.sh` check both. If an SRA breaks its rule anyway, it is printed
as `{$signed(a) >>> n}`: the braces make Verilog shift at the width of `a` and then
zero-extend or cut, which is what the interpreter does (checked for all 4-bit
inputs in Icarus). Without them Verilog would sign-extend `a` to the width of `rd`
first.

## Duplicate names and duplicate assignments

`Context::new` in `verilog.rs` checks two different kinds of duplicates:

| Problem | Example | How it is detected |
|---------|---------|--------------------|
| A name declared twice | `.wire ys_w3 4` appears two times | `HashMap::insert` returns `Some(old value)` if the name was already in the `signals` table |
| A signal assigned twice | two instructions both write `ys_w4` | `HashSet::insert` returns `false` if the name was already in the `driven` set |

The second case matters because two `assign`s to the same wire in Verilog means two
drivers, which is an error. A `HashMap` is used for declarations because it also has
to store each name's kind and width; the `HashSet` only needs to remember names.

**What the Manticore frontend does.** `manticore_writer.cc` has no duplicate check;
it avoids duplicates by construction:

- **Unique names.** `NameBuilder::next()` builds names as `ys_` + prefix + counter and
  increments the counter every time. Wires (`w`) and registers (`r`, `i`, `o`) share
  one counter, which is why `stepper.masm` has `ys_r0, ys_i1, ys_o2, ys_w3, ...`.
  Constants (`c`) have their own counter, but the different prefix keeps
  `ys_c3` and `ys_w3` apart.
- **Each object declared once.** Before writing a `.wire`, `.reg` or `.const`, the
  writer looks it up in a `dict` (`wires`, `states`, `constants`). If it already
  exists, the existing name is reused. Constants are looked up by value, so the
  constant `1` gets a single `.const` that all instructions share.
- **One driver per signal.** Yosys runs `check -assert` earlier in the pipeline,
  which rejects designs where a signal has more than one driver.

So MASM straight from the frontend should never contain duplicates. The checks in
this tool are a safety net for MASM from other sources (hand-written test files,
edited files, or a different version of the writer). The frontend guarantees
uniqueness by construction; this tool verifies it instead of assuming it.

## Worked example: `stepper`

`stepper.sv` counts `step` up by 1 every clock, adds 2 to `total` whenever
`step == 3`, and stops the simulation when `total == 6`. In the MASM the names are
replaced by Yosys-generated ones:

| MASM name | Meaning in `stepper.sv` |
|-----------|-------------------------|
| `ys_i1` / `ys_w3` | `total` (current value) |
| `ys_o2` / `ys_w4` | next value of `total` = `step == 3 ? total + 2 : total` |
| `ys_i15` / `ys_w5` | `step` (current value) |
| `ys_o16` / `ys_w7` | next value of `step` = `step + 1` |
| `ys_w10` | `step == 3` |
| `ys_w11` | `total == 6` |
| `ys_i18` / `ys_w20` | registered "finish" flag; `FINISH` fires when it is 1 |
| `ys_c0`, `ys_c1`, ... | constants 1, 2, 6, 3, 0; most are zero-extended to 4 bits with `PADZERO` |

The finish condition goes through a register (`ys_r17`), so it changes right after a
clock edge. That is why `always @(*) if (ys_w20) $finish;` behaves like the original
`$finish` inside `always @(posedge clock)`.

## Limitations

- Only the instructions in the table above are supported; anything else
  (`$display`, STOP, ASSERT, ...) is a parse error.
- Memories are parsed, but no Verilog is generated for them: the program stops with
  "parsed but not implemented yet".
- The order of the PARMUX cases cannot be checked with EQY on frontend output, because
  the conditions there are one-hot, so any order gives the same result. The unit test
  `parmux_last_case_is_outermost` pins the order instead.
- Annotations are parsed, but only `@DEBUGSYMBOL` on a def, and `@MEMBLOCK` and
  `@MEMINIT` on a `.mem`, are kept.
- A `.const` value that does not fit in its declared width is an error.
- The test designs need a `$finish`: without a system call the frontend removes all
  logic (`Main` has no outputs) and stops with "Could not detect the clock!".
  The frontend defines `SYNTHESIS`, so that `$finish` must not be inside
  `` `ifndef SYNTHESIS ``. The designs use `` `ifndef EQY `` instead.
- `masm_parser <file.masm>` always writes a module `Main` with clock `clock`. `verify`
  uses the names of the original design instead.
- `verify` reads the original design with `-DEQY` (like the `.eqy` files), so `$finish`
  must be guarded with `` `ifndef EQY ``. All designs in `designs/` do this and pass.
- Signals inside submodules are matched by their flattened name (`slow.value`), which
  the generator prints as the escaped identifier `\slow.value`.

### `$finish` and EQY

- **Not checked by EQY.** `$finish` is a simulation command, not hardware. Every
  original design guards it with `` `ifndef EQY `` and the `.eqy` files read it with
  `-DEQY`. The generated file puts it inside `` `ifndef SYNTHESIS ``, which Yosys'
  `read_verilog` defines. So EQY never sees it. (Changing the finish condition in
  `stepper_generated.sv` still gives an EQY PASS.)
- `scripts/sim_check.sh` only simulates stepper so far.
- **Checked by simulation instead.** `scripts/sim_check.sh` runs both designs in Icarus
  Verilog and compares `step`/`total` every cycle and the time `$finish` is called. It
  also checks that a broken finish condition is detected.
- The guard is now printed by the generator itself, so `stepper_generated.sv` is exactly what
  `cargo run` produces (CI regenerates it and fails if the committed file differs).
