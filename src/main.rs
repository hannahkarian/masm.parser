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
  masm_parser verify <design.sv>... [--out <dir>] [--no-mutant]
      Verilog -> main.masm -> Verilog, then EQY against the original design";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("verify") => pipeline::verify(&args[1..]),
        Some(path) if !path.starts_with('-') => {
            let output = args.get(1).map(String::as_str).unwrap_or(DEFAULT_OUTPUT);
            masm_to_verilog(path, output, "Main", "clock")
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
    masm_path: &str,
    output: &str,
    top: &str,
    clock: &str,
) -> Result<(), String> {
    let text = std::fs::read_to_string(masm_path)
        .map_err(|e| format!("could not read {masm_path}: {e}"))?;

    let program = masm::ProgramParser::new().parse(&text).map_err(|e| {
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
        let mut message = format!("parse error in {masm_path}");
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
    })?;

    let mut ctx = verilog::Context::new(&program, top, clock).map_err(|errors| {
        errors
            .iter()
            .map(|e| format!("error: {e}"))
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    for warning in &ctx.warnings {
        eprintln!("warning: {}", warning);
    }
    ctx.source = Some(masm_path.to_string());

    let verilog = verilog::render(&program, &ctx);
    std::fs::write(output, verilog).map_err(|e| format!("could not write {output}: {e}"))?;
    println!("wrote {}", output);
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
