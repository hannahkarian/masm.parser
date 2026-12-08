//! `masm_parser verify`: the whole roundtrip for one design, in one command.
//!
//! ```text
//! design.sv (one or more files)
//!   1. frontend (hana-manticore)     -> <out>/main.masm
//!   2. query top module and clock    -> <out>/design_ports.txt
//!   3. parse + generate (this crate) -> <out>/main_generated.sv
//!   4. EQY: design.sv vs generated   -> <out>/main.eqy, <out>/eqy.log
//!   5. EQY on a broken copy          -> <out>/mutant.eqy, <out>/mutant_eqy.log
//! ```
//!
//! Step 5 is the negative control from scripts/eqy_check.sh, made automatic: every
//! register update in the parsed MASM program is inverted, and EQY must then FAIL. If
//! that copy also passes, EQY is not really comparing the logic (the old vacuous-pass bug).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use num_bigint::BigUint;

use crate::ast::{BinaryOp, Def, Instruction, Program};

const GATE: &str = "main_generated.sv";
const MUTANT: &str = "main_mutant.sv";
const PORTS_FILE: &str = "design_ports.txt";

struct Options {
    files: Vec<PathBuf>,
    out: PathBuf,
    mutant: bool,
}

fn parse_args(args: &[String]) -> Result<Options, String> {
    let mut files = Vec::new();
    let mut out = None;
    let mut mutant = true;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = Some(PathBuf::from(args.next().ok_or("--out needs a directory")?)),
            "--no-mutant" => mutant = false,
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            file => {
                let path = PathBuf::from(file);
                // Unlike hana-manticore, a missing file is an error here: EQY compares
                // against exactly these files, so silently dropping one would change
                // the design being checked.
                if !path.is_file() {
                    return Err(format!("file does not exist: {file}"));
                }
                files.push(std::path::absolute(&path).map_err(|e| e.to_string())?);
            }
        }
    }
    let first = files
        .first()
        .ok_or("verify needs at least one Verilog file")?;
    let stem = first.file_stem().unwrap_or_default().to_string_lossy();
    let out = out.unwrap_or_else(|| PathBuf::from("build/verify").join(stem.as_ref()));
    Ok(Options { files, out, mutant })
}

pub fn verify(args: &[String]) -> Result<(), String> {
    let opts = parse_args(args)?;
    fs::create_dir_all(&opts.out)
        .map_err(|e| format!("could not create {}: {e}", opts.out.display()))?;
    let out = std::path::absolute(&opts.out).map_err(|e| e.to_string())?;

    step(1, "frontend: Verilog -> main.masm");
    let masm = hana_manticore::run_manticore_frontend(&opts.files, &out)
        .map_err(|e| format!("frontend failed: {e}"))?;

    step(2, "top module and clock");
    let (top, clock) = top_and_clock(&opts.files, &out)?;
    println!("top module `{top}`, clock `{clock}`");

    step(3, "parse main.masm -> generate Verilog");
    let mut program = crate::parse_masm(&masm)?;
    crate::write_verilog(&program, &masm, &out.join(GATE), &top, &clock)?;

    step(4, "EQY: original design vs generated Verilog (must PASS)");
    fs::write(out.join("main.eqy"), eqy_config(&opts.files, &top, GATE))
        .map_err(|e| e.to_string())?;
    let real = run_eqy(&out, "main", "eqy.log")?;
    println!(
        "result: {}, partitions compared: {}",
        real.status, real.partitions
    );

    let mut problems = Vec::new();
    if real.status != "PASS" {
        problems.push(format!(
            "EQY did not pass (see {})",
            out.join("eqy.log").display()
        ));
    }
    if real.partitions == 0 {
        problems.push(
            "EQY compared 0 partitions, so the PASS means nothing (vacuous pass)".to_string(),
        );
    }

    let mutant_note = if opts.mutant && problems.is_empty() {
        step(
            5,
            "EQY: copy with every register update inverted (must FAIL)",
        );
        if invert_register_updates(&mut program) {
            crate::write_verilog(&program, &masm, &out.join(MUTANT), &top, &clock)?;
            fs::write(
                out.join("mutant.eqy"),
                eqy_config(&opts.files, &top, MUTANT),
            )
            .map_err(|e| e.to_string())?;
            let m = run_eqy(&out, "mutant", "mutant_eqy.log")?;
            println!("result: {}", m.status);
            if m.status == "FAIL" {
                "caught (FAIL), so EQY really compares the registers"
            } else {
                problems.push(format!(
                    "the broken copy was not caught (got {}): EQY does not see the registers, \
                     so the PASS above is not meaningful",
                    m.status
                ));
                "not caught"
            }
        } else {
            let note = "skipped: the design has no registers";
            println!("{note}");
            note
        }
    } else {
        "skipped (--no-mutant)"
    };

    println!();
    println!("files in {}:", out.display());
    println!("  main.masm, {GATE}, main.eqy, eqy.log");
    if problems.is_empty() {
        println!(
            "RESULT: PASS ({} partitions proved equivalent; broken copy {mutant_note})",
            real.partitions
        );
        Ok(())
    } else {
        Err(format!(
            "RESULT: NOT VERIFIED\n  - {}",
            problems.join("\n  - ")
        ))
    }
}

fn step(n: u32, what: &str) {
    println!("\n== {n}. {what}");
}

fn yosys_file_list(files: &[PathBuf]) -> String {
    files
        .iter()
        .map(|f| format!("\"{}\"", f.display()))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Asks the frontend's Yosys for the top module and its input ports. The frontend
/// only accepts a top module with exactly one 1-bit input, the clock, and no outputs
/// (manticore_check). The generated module must use the same two names, or EQY
/// cannot match the designs.
fn top_and_clock(files: &[PathBuf], out: &Path) -> Result<(String, String), String> {
    let script = format!(
        "read_verilog -sv -masm {}; hierarchy -check -auto-top; select -write {PORTS_FILE} A:top/i:*",
        yosys_file_list(files)
    );
    let result = Command::new(hana_manticore::frontend_bin())
        .current_dir(out)
        .args(["-q", "-p", &script])
        .output()
        .map_err(|e| format!("could not run the frontend: {e}"))?;
    if !result.status.success() {
        return Err(format!(
            "could not find the top module:\n{}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    let ports = fs::read_to_string(out.join(PORTS_FILE)).map_err(|e| e.to_string())?;
    parse_top_ports(&ports)
}

/// `select -write` output, one `Module/port` per line -> (top, clock).
fn parse_top_ports(text: &str) -> Result<(String, String), String> {
    let ports: Vec<(&str, &str)> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| l.trim().split_once('/'))
        .collect();
    match ports.as_slice() {
        [(top, clock)] => Ok((top.to_string(), clock.to_string())),
        [] => {
            Err("the top module has no input; Manticore needs exactly one (the clock)".to_string())
        }
        many => Err(format!(
            "top module `{}` has {} inputs; Manticore needs exactly one (the clock)",
            many[0].0,
            many.len()
        )),
    }
}

/// The EQY configuration, the same as the hand-written designs/*/*.eqy files but for
/// any top module and any number of input files.
fn eqy_config(files: &[PathBuf], top: &str, gate: &str) -> String {
    format!(
        "# Written by `masm_parser verify`. [gold] = the original design, [gate] = {gate}.
#
# The top module has no outputs, so without help Yosys would delete all logic as
# unused and EQY would \"prove\" two empty modules equal. The user-named wires are
# therefore marked `keep` in the gold design; the gate design already has
# `(* keep *)` aliases with the same names, printed from @DEBUGSYMBOL.
# `w:* w:$* %d` = all wires minus the auto-generated `$...` ones.
# -flatten: the frontend flattens the design, so the gold side is flattened too.
# -DEQY: designs guard their $finish with `ifndef EQY (not SYNTHESIS, which the
# frontend defines too and which would make it delete the whole design).

[gold]
read_verilog -sv -DEQY {files}
setattr -set keep 1 w:* w:$* %d
prep -flatten -top {top}

[gate]
read_verilog -sv {gate}
prep -top {top}

# The partitions contain registers, so a sequential proof (sat -tempinduct) is needed.
[strategy sat]
use sat
depth 10
",
        files = yosys_file_list(files)
    )
}

struct EqyResult {
    status: &'static str,
    partitions: usize,
}

/// Runs `eqy -f <name>.eqy` in `dir` and reads the result the same way
/// scripts/eqy_check.sh does.
fn run_eqy(dir: &Path, name: &str, log: &str) -> Result<EqyResult, String> {
    let output = Command::new("eqy")
        .current_dir(dir)
        .args(["-f", &format!("{name}.eqy")])
        .output()
        .map_err(|e| format!("could not run eqy (is it on the PATH?): {e}"))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    fs::write(dir.join(log), &text).map_err(|e| e.to_string())?;
    let status = if output.status.success() && text.contains("DONE (PASS") {
        "PASS"
    } else if text.contains("DONE (FAIL") {
        "FAIL"
    } else {
        "ERROR"
    };
    let partitions = fs::read_to_string(dir.join(name).join("partition.list"))
        .map(|list| list.lines().count())
        .unwrap_or(0);
    Ok(EqyResult { status, partitions })
}

/// Breaks every register on purpose, in the MASM program itself: the value a register
/// takes on the clock edge becomes the inverse of the right one. For
/// `.reg r 4 .input cur .output next` this adds
///
/// ```text
/// .wire next 4                         (still driven by the original logic)
/// .const mutant_ones_next 4 0b1111
/// XOR mutant_next, next, mutant_ones_next;
/// ```
///
/// and the register's `.output` becomes `mutant_next`. MASM has no NOT, so the
/// inversion is an XOR with all ones. Returns false if there is no register to invert.
fn invert_register_updates(program: &mut Program) -> bool {
    let mut changed = false;
    for process in &mut program.processes {
        let mut added_defs = Vec::new();
        for def in &mut process.defs {
            let Def::Reg { width, next, .. } = def else {
                continue;
            };
            let width = *width;
            let correct = std::mem::replace(next, format!("mutant_{next}"));
            let ones = format!("mutant_ones_{correct}");
            process.instructions.push(Instruction::Binary {
                op: BinaryOp::Xor,
                rd: next.clone(),
                rs1: correct.clone(),
                rs2: ones.clone(),
            });
            added_defs.push(Def::Const {
                name: ones,
                width,
                value: (BigUint::from(1u32) << width) - 1u32,
            });
            added_defs.push(Def::Wire {
                name: correct,
                width,
            });
            changed = true;
        }
        process.defs.extend(added_defs);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_and_clock_from_select_output() {
        assert_eq!(
            parse_top_ports("Main/clock\n"),
            Ok(("Main".to_string(), "clock".to_string()))
        );
        assert!(parse_top_ports("").unwrap_err().contains("no input"));
        assert!(parse_top_ports("Top/clk\nTop/rst\n")
            .unwrap_err()
            .contains("`Top` has 2 inputs"));
    }

    #[test]
    fn eqy_config_lists_every_file_and_the_top() {
        let files = [PathBuf::from("/d/top.sv"), PathBuf::from("/d/sub.sv")];
        let config = eqy_config(&files, "Top", GATE);
        assert!(config.contains("read_verilog -sv -DEQY \"/d/top.sv\" \"/d/sub.sv\"\n"));
        assert!(config.contains("prep -flatten -top Top\n"));
        assert!(config.contains("read_verilog -sv main_generated.sv\nprep -top Top\n"));
        assert!(config.contains("setattr -set keep 1 w:* w:$* %d"));
    }

    /// The stepper's MASM, rendered once as it is and once with the registers inverted.
    fn stepper(invert: bool) -> (bool, String) {
        let masm = Path::new(env!("CARGO_MANIFEST_DIR")).join("designs/stepper/stepper.masm");
        let mut program = crate::parse_masm(&masm).unwrap();
        let changed = invert && invert_register_updates(&mut program);
        let ctx = crate::verilog::Context::new(&program, "Main", "clock").unwrap();
        (changed, crate::verilog::render(&program, &ctx))
    }

    #[test]
    fn mutant_inverts_every_register_update() {
        let (changed, broken) = stepper(true);
        assert!(changed);
        // the registers now load the inverted value...
        assert!(broken.contains("ys_i1 <= mutant_ys_o2;"));
        assert!(broken.contains("ys_i15 <= mutant_ys_o16;"));
        assert!(broken.contains("ys_i18 <= mutant_ys_o19;"));
        assert!(broken.contains("assign mutant_ys_o2 = ys_o2 ^ mutant_ones_ys_o2;"));
        assert!(broken.contains("assign mutant_ys_o19 = ys_o19 ^ mutant_ones_ys_o19;"));
        assert!(broken.contains("4'b1111"));
        // ...and nothing that was there before is lost: every original line except
        // the three register updates is still in the broken copy. Comments are left
        // out: the "next value" comment moves to the `mutant_` wire.
        let code = |line: &str| line.split("//").next().unwrap().trim_end().to_string();
        let (_, original) = stepper(false);
        let broken_code: Vec<String> = broken.lines().map(code).collect();
        let missing: Vec<String> = original
            .lines()
            .map(code)
            .filter(|l| !l.is_empty() && !broken_code.contains(l))
            .collect();
        assert_eq!(
            missing,
            [
                "        ys_i1 <= ys_o2;",
                "        ys_i15 <= ys_o16;",
                "        ys_i18 <= ys_o19;"
            ]
        );
    }

    #[test]
    fn no_mutant_without_registers() {
        let mut program = Program {
            processes: Vec::new(),
        };
        assert!(!invert_register_updates(&mut program));
    }
}
