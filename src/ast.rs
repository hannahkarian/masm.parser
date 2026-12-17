#![allow(dead_code)] // some fields are only printed for now

use num_bigint::BigUint;

#[derive(Debug)]
pub struct Program {
    pub processes: Vec<Process>,
}

/// One `.proc <name>:` block.
#[derive(Debug)]
pub struct Process {
    pub name: String,
    pub defs: Vec<Def>,
    pub instructions: Vec<Instruction>,
    pub debug_symbols: Vec<DebugSymbol>,
}

/// `@DEBUGSYMBOL [ symbol = "total" ]` written just before `.wire ys_w3 4` means:
/// the MASM signal `ys_w3` is called `total` in the original Verilog.
#[derive(Debug, PartialEq)]
pub struct DebugSymbol {
    pub symbol: String,
    pub signal: String,
}

/// `@MEMBLOCK [ block = "mem", width = 8, capacity = 16 ]`
#[derive(Debug, PartialEq)]
pub struct Annotation {
    pub name: String,
    pub fields: Vec<(String, AnnotationValue)>,
}

#[derive(Debug, PartialEq)]
pub enum AnnotationValue {
    Str(String),
    Int(u64),
}

#[derive(Debug)]
pub enum Def {
    /// `.wire ys_w3 1`
    Wire { name: String, width: u32 },
    /// `.const ys_c0 1 0b1`
    Const {
        name: String,
        width: u32,
        value: BigUint,
    },
    /// `.reg ys_r0 1 .input ys_i1 0b0 .output ys_o2`
    ///
    /// `current` (`.input`) is the stored value the logic reads, `next` (`.output`)
    /// is the value it takes on the next clock edge.
    Reg {
        name: String,
        width: u32,
        current: String,
        init: Option<BigUint>,
        next: String,
    },
    /// `.mem ys_m32 16 16` — a memory of `capacity` words of `width` bits.
    ///
    /// `annotations` holds the `@MEMBLOCK` (original name and size) and `@MEMINIT`
    /// (file with the initial contents) written before it, in file order.
    ///
    /// Only parsed for now: `Context::new` in verilog.rs stops with an error.
    Mem {
        name: String,
        width: u32,
        capacity: u32,
        annotations: Vec<Annotation>,
    },
}

/// The twelve ALU operations the frontend writes. They all look like
/// `OP rd, rs1, rs2;`, like `BinaryArithmetic` in the Scala compiler, but they do
/// not all have the same width rules; see `width_rule` in verilog.rs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinaryOp {
    Add,
    Sub,
    Mul,
    And,
    Or,
    Xor,
    /// Shift left logical: `rs1 << rs2`
    Sll,
    /// Shift right logical (fill with zeros): `rs1 >> rs2`
    Srl,
    /// Shift right arithmetic (fill with the sign bit of `rs1`)
    Sra,
    /// Set if equal: `rs1 == rs2`
    Seq,
    /// Set if less than, unsigned
    Slt,
    /// Set if less than, signed (two's complement)
    Slts,
}

impl BinaryOp {
    /// The name in the MASM file.
    pub fn mnemonic(self) -> &'static str {
        match self {
            BinaryOp::Add => "ADD",
            BinaryOp::Sub => "SUB",
            BinaryOp::Mul => "MUL",
            BinaryOp::And => "AND",
            BinaryOp::Or => "OR",
            BinaryOp::Xor => "XOR",
            BinaryOp::Sll => "SLL",
            BinaryOp::Srl => "SRL",
            BinaryOp::Sra => "SRA",
            BinaryOp::Seq => "SEQ",
            BinaryOp::Slt => "SLT",
            BinaryOp::Slts => "SLTS",
        }
    }
}

#[derive(Debug)]
pub enum Instruction {
    /// `MOV rd, rs;`
    Mov { rd: String, rs: String },
    /// `ADD rd, rs1, rs2;` and the other operations in `BinaryOp`: `rd = rs1 <op> rs2`.
    Binary {
        op: BinaryOp,
        rd: String,
        rs1: String,
        rs2: String,
    },
    /// `MUX rd, sel, rfalse, rtrue;` — note the false value comes first
    /// (same order as `instr.MUX` in manticore_writer.cc).
    Mux {
        rd: String,
        sel: String,
        rfalse: String,
        rtrue: String,
    },
    /// `PADZERO rd, rs, width;` — `rs` zero-extended to `width` bits
    PadZero { rd: String, rs: String, width: u32 },
    /// `SLICE rd, rs, offset, length;` — `length` bits of `rs`, starting at bit
    /// `offset` (Verilog `rs[offset +: length]`). The frontend writes it for a
    /// bit-select or part-select; the Scala interpreter computes
    /// `(rs >> offset) & ((1 << length) - 1)`.
    Slice {
        rd: String,
        rs: String,
        offset: u32,
        length: u32,
    },
    /// `PARMUX rd, c1 ? v1, c2 ? v2, ..., default;` — a parallel multiplexer, which
    /// the frontend writes for a Yosys `$pmux` cell (a `case` statement). `rd` gets
    /// the `choice` whose `cond` is 1, or `default` when none is. There is at least
    /// one case, as in the Scala grammar (`rep1sep`).
    ///
    /// The conditions are meant to be one-hot. If several are 1, the Scala
    /// compiler's `ParMuxDeconstruction` (a chain of MUXes, the last case outermost)
    /// picks the *last* one, and so does Yosys' own model of `$pmux` in `sat`.
    ParMux {
        rd: String,
        cases: Vec<ParMuxCase>,
        default: String,
    },
    /// `(order) FINISH cond;`
    Finish { order: u32, cond: String },
    /// `(mem, n) LLD rd, mem[ addr ];` (or `LD`) — `rd` gets the word at `addr`.
    /// Only parsed for now, like `Def::Mem`.
    Load {
        order: MemoryOrder,
        rd: String,
        mem: String,
        addr: String,
    },
    /// `(mem, n) LST rs, mem[ addr ], pred;` (or `ST`) — writes `rs` to the word at
    /// `addr` when `pred` is 1, or always when there is no `pred`.
    /// Only parsed for now, like `Def::Mem`.
    ///
    /// There is no byte enable in MASM: for a write to part of a word the frontend
    /// loads the old word, replaces some of its bits, and stores the result.
    Store {
        order: MemoryOrder,
        rs: String,
        mem: String,
        addr: String,
        pred: Option<String>,
    },
}

/// The `(mem, n)` in front of a load or store: its place `order` among the accesses
/// to memory `mem`. The name is written again in `mem[ addr ]`; both are stored, as
/// in the Scala compiler, and it is not checked that they are the same.
#[derive(Debug, PartialEq)]
pub struct MemoryOrder {
    pub mem: String,
    pub order: u32,
}

/// One `cond ? choice` of a PARMUX.
#[derive(Debug)]
pub struct ParMuxCase {
    pub cond: String,
    pub choice: String,
}

/// What the grammar produces: a flat list of these, which `build_program` groups
/// into processes.
#[derive(Debug)]
pub enum Item {
    Annotation(Annotation),
    Proc(String),
    Def(Def),
    Instruction(Instruction),
}

impl Def {
    /// The name an annotation in front of this def refers to.
    pub fn signal_name(&self) -> &str {
        match self {
            Def::Wire { name, .. } | Def::Const { name, .. } | Def::Mem { name, .. } => name,
            Def::Reg { current, .. } => current,
        }
    }
}

/// Annotations are written *before* the item they describe, so they are collected
/// in `pending` and handed to the next item. Only `@DEBUGSYMBOL` on a def, and
/// `@MEMBLOCK` and `@MEMINIT` on a `.mem`, are kept for now; all other annotations
/// are dropped.
pub fn build_program(items: Vec<Item>) -> Result<Program, String> {
    let mut processes: Vec<Process> = Vec::new();
    let mut pending: Vec<Annotation> = Vec::new();
    for item in items {
        if let Item::Annotation(a) = item {
            pending.push(a);
            continue;
        }
        let annotations = std::mem::take(&mut pending);
        if let Item::Proc(name) = item {
            processes.push(Process {
                name,
                defs: Vec::new(),
                instructions: Vec::new(),
                debug_symbols: Vec::new(),
            });
            continue;
        }
        let process = processes
            .last_mut()
            .ok_or_else(|| "definition or instruction outside .proc".to_string())?;
        match item {
            Item::Def(mut d) => {
                for a in annotations.iter().filter(|a| a.name == "DEBUGSYMBOL") {
                    for (key, value) in &a.fields {
                        if let ("symbol", AnnotationValue::Str(symbol)) = (key.as_str(), value) {
                            process.debug_symbols.push(DebugSymbol {
                                symbol: symbol.clone(),
                                signal: d.signal_name().to_string(),
                            });
                        }
                    }
                }
                if let Def::Mem {
                    annotations: kept, ..
                } = &mut d
                {
                    kept.extend(
                        annotations
                            .into_iter()
                            .filter(|a| a.name == "MEMBLOCK" || a.name == "MEMINIT"),
                    );
                }
                process.defs.push(d);
            }
            Item::Instruction(i) => process.instructions.push(i),
            Item::Proc(_) | Item::Annotation(_) => unreachable!("handled above"),
        }
    }
    Ok(Program { processes })
}
