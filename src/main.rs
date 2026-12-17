use std::path::Path;

use lalrpop_util::lalrpop_mod;

mod ast;
mod pipeline;
mod verilog;
lalrpop_mod!(masm);

#[cfg(test)]
mod tests;

const DEFAULT_OUTPUT: &str = "generated.sv";

const USAGE: &str = "usage:
  masm_parser <file.masm> [output.sv]
      MASM -> Verilog (writes generated.sv when no output file is given)
  masm_parser parse <file.masm>
      parse only, and print what was parsed (no checks, no Verilog)
  masm_parser verify <design.sv>... [--out <dir>] [--no-mutant]
      Verilog -> main.masm -> Verilog, then EQY against the original design";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("verify") => pipeline::verify(&args[1..]),
        Some("parse") => match &args[1..] {
            [path] => parse_masm(Path::new(path)).map(|program| print!("{}", dump(&program))),
            _ => Err(USAGE.to_string()),
        },
        Some(path) if !path.starts_with('-') => {
            let output = args.get(1).map(String::as_str).unwrap_or(DEFAULT_OUTPUT);
            masm_to_verilog(Path::new(path), Path::new(output), "Main", "clock")
        }
        _ => Err(USAGE.to_string()),
    };
    if let Err(message) = result {
        eprintln!("{message}");
        std::process::exit(1);
    }
}

/// Parses `masm_path`, checks it, and writes it as a Verilog module `top` with the
/// single input `clock`. Warnings are printed; errors are returned as one message.
pub fn masm_to_verilog(
    masm_path: &Path,
    output: &Path,
    top: &str,
    clock: &str,
) -> Result<(), String> {
    let program = parse_masm(masm_path)?;
    write_verilog(&program, masm_path, output, top, clock)
}

/// Reads and parses a MASM file. A parse error names the line and column.
pub fn parse_masm(masm_path: &Path) -> Result<ast::Program, String> {
    let text = std::fs::read_to_string(masm_path)
        .map_err(|e| format!("could not read {}: {e}", masm_path.display()))?;

    masm::ProgramParser::new().parse(&text).map_err(|e| {
        // LALRPOP reports byte offsets as `start:end`; show the start as line/column
        // plus the MASM line itself, so an unsupported instruction is easy to spot.
        let start = match &e {
            lalrpop_util::ParseError::InvalidToken { location } => Some(*location),
            lalrpop_util::ParseError::UnrecognizedToken {
                token: (s, _, _), ..
            }
            | lalrpop_util::ParseError::ExtraToken { token: (s, _, _) } => Some(*s),
            _ => None,
        };
        let mut message = format!("parse error in {}", masm_path.display());
        if let Some(start) = start {
            let at = LineCol::of(&text, start);
            let line = text.lines().nth(at.0 - 1).unwrap_or("").trim();
            message += &format!(" at {at}:\n    {line}");
        }
        let detail = e.map_location(|at| LineCol::of(&text, at)).to_string();
        // drop LALRPOP's own `found at <start>:<end>` part, the position is printed above
        let detail = match detail.split_once(" found at ") {
            Some((what, rest)) => format!("{what}{}", rest.find('\n').map_or("", |i| &rest[i..])),
            None => detail,
        };
        format!("{message}\n{detail}")
    })
}

/// What `masm_parser parse` prints: per process its defs, then its instructions, one
/// per line as stored in the ast.rs types, and the @DEBUGSYMBOL names. The checks of
/// `Context::new` are not run, so this also works for parts the generator cannot
/// print yet, such as memories.
pub fn dump(program: &ast::Program) -> String {
    let mut out = String::new();
    for process in &program.processes {
        out += &format!("process {}\n", process.name);
        out += &format!("  defs ({}):\n", process.defs.len());
        for def in &process.defs {
            out += &format!("    {def:?}\n");
        }
        out += &format!("  instructions ({}):\n", process.instructions.len());
        for instruction in &process.instructions {
            out += &format!("    {instruction:?}\n");
        }
        out += &format!("  debug symbols ({}):\n", process.debug_symbols.len());
        for symbol in &process.debug_symbols {
            out += &format!("    {symbol:?}\n");
        }
    }
    out
}

/// Checks `program` and writes it to `output` as a Verilog module `top` with the
/// single input `clock`. `source` is only named in the header comment.
pub fn write_verilog(
    program: &ast::Program,
    source: &Path,
    output: &Path,
    top: &str,
    clock: &str,
) -> Result<(), String> {
    let mut ctx = verilog::Context::new(program, top, clock).map_err(|errors| {
        errors
            .iter()
            .map(|e| format!("error: {e}"))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    for warning in &ctx.warnings {
        eprintln!("warning: {}", warning);
    }
    ctx.source = Some(source.display().to_string());

    let verilog = verilog::render(program, &ctx);
    std::fs::write(output, verilog)
        .map_err(|e| format!("could not write {}: {e}", output.display()))?;
    println!("wrote {}", output.display());
    Ok(())
}

/// A parse error position as line and column (both from 1) instead of a byte offset,
/// so an unsupported instruction can be found in the MASM file directly.
struct LineCol(usize, usize);

impl LineCol {
    fn of(text: &str, offset: usize) -> LineCol {
        let before = &text[..offset.min(text.len())];
        let line = before.matches('\n').count() + 1;
        let column = before.len() - before.rfind('\n').map_or(0, |i| i + 1) + 1;
        LineCol(line, column)
    }
}

impl std::fmt::Display for LineCol {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "line {}, column {}", self.0, self.1)
    }
}
