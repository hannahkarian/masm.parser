use crate::{masm, verilog};

/// Parse, check and print: `Ok((verilog, warnings))` or `Err(messages)`.
fn generate(text: &str) -> Result<(String, Vec<String>), Vec<String>> {
    let program = masm::ProgramParser::new()
        .parse(text)
        .map_err(|e| vec![e.to_string()])?;
    let ctx = verilog::Context::new(&program, "Main", "clock")?;
    let warnings = ctx.warnings.clone();
    Ok((verilog::render(&program, &ctx), warnings))
}

/// Wraps a few lines in a `.prog`/`.proc` header.
fn prog(body: &str) -> String {
    format!(".prog:\n.proc main:\n{body}\n")
}

fn errors(body: &str) -> Vec<String> {
    generate(&prog(body)).expect_err("expected an error")
}

fn verilog_of(body: &str) -> String {
    generate(&prog(body)).expect("expected no error").0
}

#[test]
fn mux_puts_true_value_first() {
    // MASM: MUX rd, sel, false, true
    let v = verilog_of(".wire s 1\n.wire f 4\n.wire t 4\n.wire d 4\nMUX d, s, f, t;");
    assert!(v.contains("assign d = s ? t : f;"), "{v}");
}

#[test]
fn padzero_adds_the_right_number_of_zeros() {
    let v = verilog_of(".const c 2 0b11\n.wire d 4\nPADZERO d, c, 4;");
    assert!(v.contains("assign d = {{2{1'b0}}, c};"), "{v}");
}

#[test]
fn slice_selects_bits_from_offset_up() {
    // SLICE rd, rs, offset, length  ==  rd = rs[offset +: length]
    let v = verilog_of(
        ".wire s 8\n.wire mid 3\n.wire bit 1\n.wire top 1\n\
         SLICE mid, s, 2, 3;\nSLICE bit, s, 0, 1;\nSLICE top, s, 7, 1;",
    );
    assert!(v.contains("assign mid = s[4:2];"), "{v}");
    assert!(v.contains("assign bit = s[0];"), "{v}");
    assert!(v.contains("assign top = s[7];"), "{v}");
}

#[test]
fn slice_of_a_whole_signal_has_no_bit_select() {
    // `[0]` on a 1-bit (scalar) wire would not be valid Verilog
    let v = verilog_of(
        ".wire a 1\n.wire b 1\n.wire c 4\n.wire d 4\nSLICE b, a, 0, 1;\nSLICE d, c, 0, 4;",
    );
    assert!(v.contains("assign b = a;"), "{v}");
    assert!(v.contains("assign d = c;"), "{v}");
}

#[test]
fn slice_past_the_top_warns_and_reads_zeros() {
    // The interpreter does (rs >> offset) & mask, so missing bits are 0, not x.
    let (v, w) = generate(&prog(
        ".wire s 4\n.wire a 3\n.wire b 2\nSLICE a, s, 2, 3;\nSLICE b, s, 4, 2;",
    ))
    .unwrap();
    assert!(v.contains("assign a = s[3:2];"), "{v}");
    assert!(v.contains("assign b = 2'b0;"), "{v}");
    assert_eq!(
        w.iter().filter(|m| m.contains("SLICE of")).count(),
        2,
        "{w:?}"
    );
}

#[test]
fn slice_result_width_must_match_its_length() {
    let (_, w) = generate(&prog(".wire s 8\n.wire d 4\nSLICE d, s, 0, 3;")).unwrap();
    assert!(w.iter().any(|m| m.contains("SLICE of 3 bits")), "{w:?}");
}

#[test]
fn slice_of_length_0_is_an_error() {
    let e = errors(".wire s 8\n.wire d 1\nSLICE d, s, 0, 0;");
    assert!(e.iter().any(|m| m.contains("length 0")), "{e:?}");
}

#[test]
fn slice_needs_offset_and_length() {
    let e = generate(&prog(".wire s 8\n.wire d 1\nSLICE d, s, 3;")).expect_err("parse error");
    assert!(e[0].contains("Unrecognized token"), "{e:?}");
}

const PARMUX_DEFS: &str = ".wire c1 1\n.wire c2 1\n.wire c3 1\n\
                           .wire v1 4\n.wire v2 4\n.wire v3 4\n.wire dflt 4\n.wire d 4\n";

#[test]
fn parmux_last_case_is_outermost() {
    // Same MUX chain as ParMuxDeconstruction.scala: the first case wraps the default,
    // each later case wraps the previous result. So if several conditions are 1,
    // the last one wins (Yosys' `$pmux` in `sat` does the same).
    let v = verilog_of(&format!(
        "{PARMUX_DEFS}PARMUX d, c1 ? v1, c2 ? v2, c3 ? v3, dflt;"
    ));
    assert!(
        v.contains("assign d = c3 ? v3 : c2 ? v2 : c1 ? v1 : dflt;"),
        "{v}"
    );
}

#[test]
fn parmux_with_one_case_is_a_mux() {
    let v = verilog_of(&format!("{PARMUX_DEFS}PARMUX d, c1 ? v1, dflt;"));
    assert!(v.contains("assign d = c1 ? v1 : dflt;"), "{v}");
}

#[test]
fn long_parmux_puts_each_case_on_its_own_line() {
    let defs: String = (0..8)
        .map(|i| format!(".wire condition_{i} 1\n.wire choice_{i} 4\n"))
        .collect();
    let cases: Vec<String> = (0..8)
        .map(|i| format!("condition_{i} ? choice_{i}"))
        .collect();
    let v = verilog_of(&format!(
        "{defs}.wire dflt 4\n.wire d 4\nPARMUX d, {}, dflt;",
        cases.join(", ")
    ));
    assert!(
        v.contains("assign d =\n        condition_7 ? choice_7 :\n"),
        "{v}"
    );
    assert!(
        v.contains("        condition_0 ? choice_0 :\n        dflt;"),
        "{v}"
    );
}

#[test]
fn parmux_widths_are_checked() {
    let (_, w) = generate(&prog(&format!(
        "{PARMUX_DEFS}.wire wide 2\n.wire narrow 2\nPARMUX d, wide ? v1, c2 ? v2, dflt;\n\
         .wire e 4\nPARMUX e, c1 ? narrow, dflt;"
    )))
    .unwrap();
    assert_eq!(
        w.iter().filter(|m| m.contains("PARMUX needs")).count(),
        2,
        "{w:?}"
    );
    let (_, w) = generate(&prog(&format!(
        "{PARMUX_DEFS}PARMUX d, c1 ? v1, c2 ? v2, dflt;"
    )))
    .unwrap();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn parmux_operands_must_be_declared_and_rd_driven_once() {
    let e = errors(&format!("{PARMUX_DEFS}PARMUX d, c1 ? v1, nope ? v2, dflt;"));
    assert!(e.iter().any(|m| m.contains("`nope` is used")), "{e:?}");
    let e = errors(&format!(
        "{PARMUX_DEFS}PARMUX d, c1 ? v1, dflt;\nMOV d, v2;"
    ));
    assert!(e.iter().any(|m| m.contains("more than one")), "{e:?}");
}

#[test]
fn parmux_needs_a_case_and_a_default() {
    for bad in [
        "PARMUX d, dflt;",              // no case
        "PARMUX d, c1 ? v1;",           // no default
        "PARMUX d, c1 ? v1, c2 ? v2,;", // trailing comma
        "PARMUX d, c1 v1, dflt;",       // missing `?`
    ] {
        let e = generate(&prog(&format!("{PARMUX_DEFS}{bad}"))).expect_err(bad);
        assert!(e[0].contains("Unrecognized token"), "{bad}: {e:?}");
    }
}

#[test]
fn add_and_seq() {
    let v = verilog_of(".wire a 4\n.wire b 4\n.wire s 4\n.wire e 1\nADD s, a, b;\nSEQ e, a, b;");
    assert!(v.contains("assign s = a + b;"), "{v}");
    assert!(v.contains("assign e = a == b;"), "{v}");
}

#[test]
fn plain_alu_operations() {
    let ops = [
        ("ADD", "+"),
        ("SUB", "-"),
        ("MUL", "*"),
        ("AND", "&"),
        ("OR", "|"),
        ("XOR", "^"),
    ];
    for (masm, verilog) in ops {
        let v = verilog_of(&format!(".wire a 4\n.wire b 4\n.wire d 4\n{masm} d, a, b;"));
        // operand order matters for SUB
        assert!(
            v.contains(&format!("assign d = a {verilog} b;")),
            "{masm}: {v}"
        );

        let (_, w) = generate(&prog(&format!(
            ".wire a 4\n.wire b 2\n.wire d 4\n{masm} d, a, b;"
        )))
        .unwrap();
        let expected = format!("{masm} operands differ in width");
        assert!(w.iter().any(|m| m.contains(&expected)), "{masm}: {w:?}");
    }
}

#[test]
fn shifts_and_comparisons() {
    let ops = [
        ("SLL", "assign d = a << b;"),
        ("SRL", "assign d = a >> b;"),
        ("SRA", "assign d = $signed(a) >>> b;"),
    ];
    for (masm, expected) in ops {
        let (v, w) = generate(&prog(&format!(
            ".wire a 4\n.wire b 3\n.wire d 4\n{masm} d, a, b;"
        )))
        .unwrap();
        assert!(v.contains(expected), "{masm}: {v}");
        assert!(w.is_empty(), "{masm}: {w:?}"); // the shift amount may be narrower
    }
    let ops = [
        ("SEQ", "assign d = a == b;"),
        ("SLT", "assign d = a < b;"),
        // both sides signed, or Verilog compares unsigned
        ("SLTS", "assign d = $signed(a) < $signed(b);"),
    ];
    for (masm, expected) in ops {
        let (v, w) = generate(&prog(&format!(
            ".wire a 4\n.wire b 4\n.wire d 1\n{masm} d, a, b;"
        )))
        .unwrap();
        assert!(v.contains(expected), "{masm}: {v}");
        assert!(w.is_empty(), "{masm}: {w:?}");
    }
}

#[test]
fn slt_and_slts_are_different_keywords() {
    // `SLTS` must not be read as `SLT` followed by something else
    let v = verilog_of(".wire a 4\n.wire b 4\n.wire d 1\n.wire e 1\nSLTS d, a, b;\nSLT e, a, b;");
    assert!(v.contains("assign d = $signed(a) < $signed(b);"), "{v}");
    assert!(v.contains("assign e = a < b;"), "{v}");
}

#[test]
fn comparisons_need_a_1_bit_result_and_equal_operands() {
    for masm in ["SEQ", "SLT", "SLTS"] {
        for body in [
            ".wire a 4\n.wire b 2\n.wire d 1",
            ".wire a 4\n.wire b 4\n.wire d 2",
        ] {
            let (_, w) = generate(&prog(&format!("{body}\n{masm} d, a, b;"))).unwrap();
            let expected = format!("{masm} needs a 1-bit result and equal-width operands");
            assert!(w.iter().any(|m| m.contains(&expected)), "{masm}: {w:?}");
        }
    }
}

#[test]
fn sll_and_srl_allow_different_result_and_operand_widths() {
    // The frontend writes both: sextConvert takes the sign bit of a 4-bit value with
    // `SRL sign(1), value(4), 3`, and a 32-bit constant is a common shift amount.
    let (v, w) = generate(&prog(
        ".wire x 4\n.const k 32 3\n.wire s 1\n.wire y 8\nSRL s, x, k;\nSLL y, x, k;",
    ))
    .unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert!(v.contains("assign s = x >> k;"), "{v}");
    assert!(v.contains("assign y = x << k;"), "{v}");
}

#[test]
fn sra_with_different_widths_warns_and_shifts_at_the_operand_width() {
    let (v, w) = generate(&prog(".wire a 4\n.wire n 3\n.wire d 6\nSRA d, a, n;")).unwrap();
    assert!(
        w.iter()
            .any(|m| m.contains("SRA result and shifted operand differ in width")),
        "{w:?}"
    );
    // `{...}`: shift at 4 bits, then zero-extend, as the Scala interpreter does
    assert!(v.contains("assign d = {$signed(a) >>> n};"), "{v}");
}

#[test]
fn alu_operations_need_all_three_operands() {
    for body in ["SUB d, a;", "XOR d, a, b, a;", "MUL d a b;"] {
        let body = format!(".wire a 4\n.wire b 4\n.wire d 4\n{body}");
        assert!(generate(&prog(&body)).is_err(), "{body}");
    }
}

#[test]
fn register_is_updated_on_the_clock() {
    let v = verilog_of(".reg r 4 .input q 0b0101 .output d\nMOV d, q;");
    assert!(v.contains("reg [3:0] q = 4'b0101;"), "{v}");
    assert!(v.contains("wire [3:0] d;"), "{v}");
    assert!(v.contains("q <= d;"), "{v}");
}

#[test]
fn finish_is_guarded_for_synthesis() {
    let v = verilog_of(".wire c 1\n(0) FINISH c;");
    let guard = v.find("`ifndef SYNTHESIS").expect("no guard");
    let finish = v.find("$finish").unwrap();
    let endif = v.find("`endif").expect("no endif");
    assert!(guard < finish && finish < endif, "{v}");
}

#[test]
fn no_guard_without_finish() {
    let v = verilog_of(".wire a 1\n.wire b 1\nMOV b, a;");
    assert!(!v.contains("SYNTHESIS"), "{v}");
}

#[test]
fn debug_symbol_becomes_a_kept_alias() {
    let v =
        verilog_of("@DEBUGSYMBOL [ symbol = \"total\" ]\n.wire ys_w3 4\n.wire a 4\nMOV ys_w3, a;");
    assert!(v.contains("(* keep *) wire [3:0] total = ys_w3;"), "{v}");
}

#[test]
fn debug_symbol_on_a_reg_names_its_current_value() {
    let v =
        verilog_of("@DEBUGSYMBOL [ symbol = \"cnt\" ]\n.reg r 2 .input q 0b0 .output d\nMOV d, q;");
    assert!(v.contains("(* keep *) wire [1:0] cnt = q;"), "{v}");
}

#[test]
fn annotations_only_apply_to_the_next_def() {
    // the SOURCEINFO in between does not break the link, the next .wire gets nothing
    let v = verilog_of(
        "@DEBUGSYMBOL [ symbol = \"x\" ]\n@SOURCEINFO [ file = \"a.sv:1\" ]\n.wire w1 1\n.wire w2 1\nMOV w1, w2;",
    );
    assert!(v.contains("(* keep *) wire x = w1;"), "{v}");
    assert_eq!(v.matches("(* keep *)").count(), 1, "{v}");
}

#[test]
fn bad_debug_symbols_are_skipped_with_a_warning() {
    let body = "@DEBUGSYMBOL [ symbol = \"top.9sub\" ]\n.wire a 1\n\
                @DEBUGSYMBOL [ symbol = \"b\" ]\n.wire b 1\n\
                @DEBUGSYMBOL [ symbol = \"reg\" ]\n.wire c 1\n\
                @DEBUGSYMBOL [ symbol = \"x\" ]\n.wire d 1\n\
                @DEBUGSYMBOL [ symbol = \"x\" ]\n.wire e 1\n\
                MOV a, b;";
    let (v, warnings) = generate(&prog(body)).unwrap();
    assert_eq!(v.matches("(* keep *)").count(), 1, "{v}"); // only the first `x`
    assert_eq!(warnings.len(), 4, "{warnings:?}");
}

#[test]
fn submodule_debug_symbol_becomes_an_escaped_identifier() {
    // The frontend flattens the design; a wire of instance `slow` is called `slow.value`.
    let v = verilog_of("@DEBUGSYMBOL [ symbol = \"slow.value\" ]\n.wire a 4\n.wire b 4\nMOV a, b;");
    assert!(v.contains("(* keep *) wire [3:0] \\slow.value = a;"), "{v}");
}

#[test]
fn duplicate_declaration_is_an_error() {
    let e = errors(".wire a 1\n.wire a 1");
    assert!(
        e.iter().any(|m| m.contains("declared more than once")),
        "{e:?}"
    );
}

#[test]
fn two_drivers_is_an_error() {
    let e = errors(".wire a 1\n.wire b 1\nMOV a, b;\nMOV a, b;");
    assert!(
        e.iter().any(|m| m.contains("more than one instruction")),
        "{e:?}"
    );
}

#[test]
fn undeclared_name_is_an_error() {
    let e = errors(".wire a 1\nMOV a, nope;");
    assert!(
        e.iter()
            .any(|m| m.contains("`nope` is used but never declared")),
        "{e:?}"
    );
}

#[test]
fn writing_a_constant_or_register_output_is_an_error() {
    let e = errors(".const c 1 0b1\n.wire a 1\nMOV c, a;");
    assert!(
        e.iter().any(|m| m.contains("cannot be the destination")),
        "{e:?}"
    );
    let e = errors(".reg r 1 .input q .output d\n.wire a 1\nMOV q, a;");
    assert!(
        e.iter().any(|m| m.contains("cannot be the destination")),
        "{e:?}"
    );
}

#[test]
fn constant_too_wide_for_its_width_is_an_error() {
    let e = errors(".const c 2 0b111");
    assert!(
        e.iter().any(|m| m.contains("does not fit in 2 bits")),
        "{e:?}"
    );
    // the largest value that fits is fine, also for 64 bits
    verilog_of(".const c 2 0b11");
    verilog_of(".const c 64 18446744073709551615");
}

#[test]
fn constants_and_init_values_can_be_wider_than_64_bits() {
    // 2^64 needs 65 bits
    let v = verilog_of(".const c 65 18446744073709551616");
    assert!(
        v.contains(&format!("localparam [64:0] c = 65'b1{};", "0".repeat(64))),
        "{v}"
    );
    let e = errors(".const c 64 18446744073709551616");
    assert!(
        e.iter().any(|m| m.contains("does not fit in 64 bits")),
        "{e:?}"
    );

    let v = verilog_of(&format!(
        ".reg r 70 .input q 0b1{} .output d\nMOV d, q;",
        "0".repeat(69)
    ));
    assert!(
        v.contains(&format!("reg [69:0] q = 70'b1{};", "0".repeat(69))),
        "{v}"
    );
}

#[test]
fn hex_decimal_and_binary_numbers_agree() {
    let v = verilog_of(".const a 8 0xfF\n.const b 8 255\n.const c 8 0b11111111");
    assert_eq!(v.matches("= 8'b11111111;").count(), 3, "{v}");
    // also as a width
    let v = verilog_of(".wire w 0x10");
    assert!(v.contains("wire [15:0] w;"), "{v}");
}

#[test]
fn too_big_width_is_a_parse_error_not_a_panic() {
    let e = errors(".wire w 4294967296");
    assert!(e[0].contains("too large"), "{e:?}");
}

#[test]
fn annotations_take_several_string_and_integer_fields() {
    use crate::ast::AnnotationValue::{Int, Str};
    let items = masm::ItemsParser::new()
        .parse("@MEMBLOCK [block = \"m\", width = 8, capacity = 0x10]\n@MEMINIT [ file = \"m.hex\", count = 0b11, width = 8 ]\n@TRACK\n@EMPTY [ ]")
        .unwrap();
    let fields: Vec<_> = items
        .into_iter()
        .map(|item| match item {
            crate::ast::Item::Annotation(a) => (a.name, a.fields),
            other => panic!("not an annotation: {other:?}"),
        })
        .collect();
    let key = |k: &str| k.to_string();
    assert_eq!(
        fields,
        vec![
            (
                key("MEMBLOCK"),
                vec![
                    (key("block"), Str(key("m"))),
                    (key("width"), Int(8)),
                    (key("capacity"), Int(16))
                ]
            ),
            (
                key("MEMINIT"),
                vec![
                    (key("file"), Str(key("m.hex"))),
                    (key("count"), Int(3)),
                    (key("width"), Int(8))
                ]
            ),
            (key("TRACK"), vec![]),
            (key("EMPTY"), vec![]),
        ]
    );
}

#[test]
fn malformed_annotations_are_parse_errors() {
    for body in [
        "@A [ k = 1, ]\n.wire w 1",
        "@A [ k ]\n.wire w 1",
        "@A [ k = 1 j = 2 ]\n.wire w 1",
        "@A [ k = 18446744073709551616 ]\n.wire w 1",
    ] {
        assert!(generate(&prog(body)).is_err(), "{body}");
    }
}

#[test]
fn debug_symbol_is_found_among_other_fields() {
    let v = verilog_of(
        "@DEBUGSYMBOL [ width = 4, symbol = \"total\" ]\n.wire w 4\n.wire a 4\nMOV w, a;",
    );
    assert!(v.contains("(* keep *) wire [3:0] total = w;"), "{v}");
}

#[test]
fn def_outside_proc_is_an_error_not_a_panic() {
    let e = generate(".prog:\n.wire a 1\n").expect_err("expected an error");
    assert!(e[0].contains("outside .proc"), "{e:?}");
}

#[test]
fn width_mismatch_is_a_warning() {
    let (_, w) = generate(&prog(".wire a 4\n.wire b 2\nMOV a, b;")).unwrap();
    assert!(w.iter().any(|m| m.contains("MOV operands differ")), "{w:?}");
}

// Memories: parsed only. The MASM below has the exact format of manticore_writer.cc
// (leading tabs, spaces inside `[ ]`), copied from the frontend's output.

/// Parses a program body and returns its only process.
fn process_of(body: &str) -> crate::ast::Process {
    let mut program = masm::ProgramParser::new()
        .parse(&prog(body))
        .unwrap_or_else(|e| panic!("{e}\n{body}"));
    program.processes.remove(0)
}

/// `(mem, order)` in front of a load or store.
fn order(mem: &str, order: u32) -> crate::ast::MemoryOrder {
    crate::ast::MemoryOrder {
        mem: mem.to_string(),
        order,
    }
}

#[test]
fn mem_keeps_its_memblock_and_meminit() {
    use crate::ast::AnnotationValue::{Int, Str};
    use crate::ast::{Annotation, Def};
    // `\mem`: the writer prints the Yosys name, which starts with a backslash
    let process = process_of(
        "\t@MEMBLOCK [block = \"\\mem\", width = 16, capacity = 16]\n\
         \t@MEMINIT [ file = \"/tmp/out/Main.mem.hex\", width = 16, count = 16]\n\
         \t.mem ys_m32 16 16",
    );
    let [Def::Mem {
        name,
        width,
        capacity,
        annotations,
    }] = process.defs.as_slice()
    else {
        panic!("expected one .mem: {:?}", process.defs);
    };
    assert_eq!((name.as_str(), *width, *capacity), ("ys_m32", 16, 16));
    let key = |k: &str| k.to_string();
    assert_eq!(
        *annotations,
        [
            Annotation {
                name: key("MEMBLOCK"),
                fields: vec![
                    (key("block"), Str(key("\\mem"))),
                    (key("width"), Int(16)),
                    (key("capacity"), Int(16)),
                ],
            },
            Annotation {
                name: key("MEMINIT"),
                fields: vec![
                    (key("file"), Str(key("/tmp/out/Main.mem.hex"))),
                    (key("width"), Int(16)),
                    (key("count"), Int(16)),
                ],
            },
        ]
    );
}

#[test]
fn memory_annotations_only_apply_to_the_next_mem() {
    // The second .mem has only a MEMBLOCK, the third has nothing; SOURCEINFO is
    // dropped, and a DEBUGSYMBOL after the memories still reaches its wire.
    let process = process_of(
        "\t@MEMBLOCK [block = \"\\ram\", width = 8, capacity = 16]\n\
         \t@MEMINIT [ file = \"ram.hex\", width = 8, count = 16]\n\
         \t.mem ys_m17 8 16\n\
         \t@SOURCEINFO [ file = \"a.sv:1\" ]\n\
         \t@MEMBLOCK [block = \"\\rom\", width = 8, capacity = 16]\n\
         \t.mem ys_m24 8 16\n\
         \t.mem ys_m25 8 16\n\
         \t@DEBUGSYMBOL [ symbol = \"q\" ]\n\
         \t.wire ys_w6 8",
    );
    let kept: Vec<(&str, Vec<&str>)> = process
        .defs
        .iter()
        .filter_map(|def| match def {
            crate::ast::Def::Mem {
                name, annotations, ..
            } => Some((
                name.as_str(),
                annotations.iter().map(|a| a.name.as_str()).collect(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        kept,
        [
            ("ys_m17", vec!["MEMBLOCK", "MEMINIT"]),
            ("ys_m24", vec!["MEMBLOCK"]),
            ("ys_m25", vec![]),
        ]
    );
    let [symbol] = process.debug_symbols.as_slice() else {
        panic!("expected one symbol: {:?}", process.debug_symbols);
    };
    assert_eq!(
        (symbol.symbol.as_str(), symbol.signal.as_str()),
        ("q", "ys_w6")
    );
}

#[test]
fn load_has_a_long_and_a_short_form() {
    for op in ["LLD", "LD"] {
        let process = process_of(&format!("\t(ys_m32, 1) {op} ys_w33, ys_m32[ ys_w7 ];"));
        let [crate::ast::Instruction::Load {
            order: o,
            rd,
            mem,
            addr,
        }] = process.instructions.as_slice()
        else {
            panic!("{op}: {:?}", process.instructions);
        };
        assert_eq!(*o, order("ys_m32", 1), "{op}");
        assert_eq!([rd, mem, addr], ["ys_w33", "ys_m32", "ys_w7"], "{op}");
    }
}

#[test]
fn store_has_a_long_and_a_short_form_and_an_optional_predicate() {
    for op in ["LST", "ST"] {
        for (pred_text, expected) in [(", ys_w3", Some("ys_w3")), ("", None)] {
            let text = format!("\t(ys_m32, 2) {op} ys_w41, ys_m32[ ys_w7 ]{pred_text};");
            let process = process_of(&text);
            let [crate::ast::Instruction::Store {
                order: o,
                rs,
                mem,
                addr,
                pred,
            }] = process.instructions.as_slice()
            else {
                panic!("{text}: {:?}", process.instructions);
            };
            assert_eq!(*o, order("ys_m32", 2), "{text}");
            assert_eq!([rs, mem, addr], ["ys_w41", "ys_m32", "ys_w7"], "{text}");
            assert_eq!(pred.as_deref(), expected, "{text}");
        }
    }
}

/// `if (we[0]) mem[addr][7:0] <= ...`: load the old word, put the new low byte in it
/// with SLICE/SLL/AND/OR, and store the result. `(0) FINISH` comes first, so this
/// also has both kinds of `(` right after each other.
const BYTE_ENABLE: &str = "\t(0) FINISH ys_w28;\n\
                           \t(ys_m32, 1) LLD ys_w33, ys_m32[ ys_w7 ];\n\
                           \tSLICE ys_w34, ys_w10, 0, 8;\n\
                           \tPADZERO ys_w35, ys_w34, 16;\n\
                           \tPADZERO ys_w36, ys_c6, 16;\n\
                           \tSLL ys_w37, ys_w36, ys_c7;\n\
                           \tOR ys_w38, ys_w37, ys_w35;\n\
                           \tAND ys_w39, ys_w38, ys_c8;\n\
                           \tAND ys_w40, ys_w33, ys_c9;\n\
                           \tOR ys_w41, ys_w39, ys_w40;\n\
                           \t(ys_m32, 2) LST ys_w41, ys_m32[ ys_w7 ], ys_w3;";

#[test]
fn byte_enable_sequence() {
    use crate::ast::{BinaryOp, Instruction};
    let process = process_of(BYTE_ENABLE);
    let instructions = &process.instructions;
    assert_eq!(instructions.len(), 11, "{instructions:?}");
    assert!(
        matches!(&instructions[0], Instruction::Finish { order: 0, cond } if cond == "ys_w28"),
        "{:?}",
        instructions[0]
    );
    // the old word is loaded first...
    assert!(
        matches!(&instructions[1], Instruction::Load { order: o, rd, .. }
            if *o == order("ys_m32", 1) && rd == "ys_w33"),
        "{:?}",
        instructions[1]
    );
    // ...and the merged word is what gets stored, at the next order number
    assert!(
        matches!(&instructions[9], Instruction::Binary { op: BinaryOp::Or, rd, .. }
            if rd == "ys_w41"),
        "{:?}",
        instructions[9]
    );
    assert!(
        matches!(&instructions[10], Instruction::Store { order: o, rs, pred: Some(pred), .. }
            if *o == order("ys_m32", 2) && rs == "ys_w41" && pred == "ys_w3"),
        "{:?}",
        instructions[10]
    );
}

#[test]
fn finish_still_parses() {
    // `(0) FINISH` and `(mem, 0) LLD` both start with `(`
    let process = process_of("\t(0) FINISH ys_w28;");
    assert!(
        matches!(process.instructions.as_slice(),
            [crate::ast::Instruction::Finish { order: 0, cond }] if cond == "ys_w28"),
        "{:?}",
        process.instructions
    );
}

#[test]
fn malformed_memory_lines_are_parse_errors() {
    for bad in [
        ".mem m 16",                // no capacity
        "(m, 0) LLD d, m;",         // no address
        "(m, 0) LLD d, m[ a ], p;", // a load has no predicate
        "(m, 0) LST s, m[ a ],;",   // trailing comma
        "(m, 0) LST s, m[ a ] p;",  // missing comma
        "(0) LLD d, m[ a ];",       // order without the memory
        "(m) LLD d, m[ a ];",       // order without the number
        "LLD d, m[ a ];",           // no order
        "(m, 0) FINISH c;",         // a memory order on FINISH
    ] {
        assert!(
            masm::ProgramParser::new().parse(&prog(bad)).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn memory_is_not_implemented_yet() {
    // One error per .mem, and no "never declared" errors for the names it uses.
    let e = errors(&format!(
        "\t.mem ys_m32 16 16\n\t.mem ys_m33 8 4\n{BYTE_ENABLE}"
    ));
    assert_eq!(
        e,
        [
            "memory `ys_m32` (.mem): parsed but not implemented yet",
            "memory `ys_m33` (.mem): parsed but not implemented yet",
        ]
    );
    // a load or store without a .mem is caught too
    let e = errors(BYTE_ENABLE);
    assert_eq!(
        e,
        [
            "load from memory `ys_m32` (LLD): parsed but not implemented yet",
            "store to memory `ys_m32` (LST): parsed but not implemented yet",
        ]
    );
}

/// The real frontend output for `designs/mem/mem.sv`: one memory, read by `data <=
/// mem[addr]`, written whole by `mem[addr] <= ...`, and written one byte at a time
/// under `if (cycle[0])` (a load, bit operations, and a store with a predicate).
/// `cargo test frontend_mem -- --nocapture` prints what was parsed.
#[test]
fn frontend_mem_design_parses() {
    use crate::ast::{AnnotationValue, Def, Instruction};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("designs/mem/mem.masm");
    let program = crate::parse_masm(&path).unwrap_or_else(|e| panic!("{e}"));
    let process = &program.processes[0];

    let mems: Vec<&Def> = process
        .defs
        .iter()
        .filter(|d| matches!(d, Def::Mem { .. }))
        .collect();
    let accesses: Vec<&Instruction> = process
        .instructions
        .iter()
        .filter(|i| matches!(i, Instruction::Load { .. } | Instruction::Store { .. }))
        .collect();
    println!("{mems:#?}\n{accesses:#?}");

    // one 16 x 16-bit memory, with the original name and the initial contents
    let [Def::Mem { name, width: 16, capacity: 16, annotations }] = mems[..] else {
        panic!("expected one .mem 16 16: {mems:?}");
    };
    let names: Vec<&str> = annotations.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["MEMBLOCK", "MEMINIT"]);
    assert!(annotations[0]
        .fields
        .contains(&("block".to_string(), AnnotationValue::Str("\\mem".to_string()))));

    // two loads and two stores, each access numbered 0..3, all to this memory
    let mut orders: Vec<u32> = accesses
        .iter()
        .map(|i| match i {
            Instruction::Load { order, mem, .. } | Instruction::Store { order, mem, .. } => {
                assert_eq!((&order.mem, mem), (name, name), "{i:?}");
                order.order
            }
            _ => unreachable!(),
        })
        .collect();
    orders.sort();
    assert_eq!(orders, [0, 1, 2, 3]);
    let loads = accesses.iter().filter(|i| matches!(i, Instruction::Load { .. })).count();
    assert_eq!(loads, 2, "the `data` read and the old word of the byte write");
    // the byte write is the only one under an `if`: its predicate is not a constant
    let preds: Vec<&str> = accesses
        .iter()
        .filter_map(|i| match i {
            Instruction::Store { pred: Some(p), .. } => Some(p.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(preds.len(), 2, "{accesses:?}");
    assert!(preds.iter().any(|p| p.starts_with("ys_w")), "{preds:?}");
}

/// `masm_parser parse` prints a program with a memory, which `Context::new` rejects.
#[test]
fn parse_command_dumps_a_memory_program() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("designs/mem/mem.masm");
    let out = crate::dump(&crate::parse_masm(&path).unwrap());
    assert!(out.starts_with("process main\n  defs ("), "{out}");
    assert!(out.contains("\n    Mem { name: \"ys_m30\", width: 16, capacity: 16,"), "{out}");
    assert_eq!(out.matches("\n    Load {").count(), 2, "{out}");
    assert_eq!(out.matches("\n    Store {").count(), 2, "{out}");
}
