//! Unions as `ginc` passes them in registers: the register test (`tests/union_registers.rs`)
//! and the speed benchmark (`benches/union_registers.rs`) build the same cases.
//!
//! Each case is one module with `make(n) U`, which picks a member of `U` from `n % 4` (three
//! in four values are the first member), and `score(value U) in 0 to 1`, which `when`s over it.
//! A driver written in domain of LLVM IR calls both in a loop, from another object, so every iteration
//! is a real call: building the union, returning it, passing it on and matching it, which is
//! what the register form decides. The driver declares the functions with the signature the
//! MLIR shows, so it follows the form whatever it is.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Case {
    pub label: &'static str,
    pub source: &'static str,
    /// Module `lib.util` of a package `lib` the case's package depends on.
    pub library: Option<&'static str>,
    /// The registers a value of the union travels in.
    pub registers: usize,
    pub why: &'static str,
}

pub const CASES: &[Case] = &[
    Case {
        label: "lookup",
        source: "\
#unrestricted
Address is in 1 to 18446744073709551615
Lookup is .Found(at Address) or .Missing

make(n in 0 to 1000000000) Lookup:
    r in 0 to 3: n % 4
    when r is in 1 to 3 then return Lookup.Found(at: r as Address)
    Lookup.Missing

score(value Lookup) in 0 to 1:
    when value is
        .Found(at) then 1
        .Missing then 0
",
        library: None,
        registers: 1,
        why: "an address that is never 0: `.Missing` is 0 in the address's register",
    },
    Case {
        label: "slot_pointer",
        source: "\
#unrestricted
Address is in 1 to 18446744073709551615
Slot(element) is .Vacant or .Full(element)

make(n in 0 to 1000000000) Slot(Address):
    r in 0 to 3: n % 4
    when r is in 1 to 3 then return .Full(r as Address)
    .Vacant

score(value Slot(Address)) in 0 to 1:
    when value is
        .Full(at) then 1
        .Vacant then 0
",
        library: None,
        registers: 1,
        why: "the same through a generic union",
    },
    Case {
        label: "maybe_small",
        source: "\
#unrestricted
Small is in 0 to 200
#unrestricted
MaybeSmall is Small or .Unknown

make(n in 0 to 1000000000) MaybeSmall:
    r in 0 to 3: n % 4
    when r is in 1 to 3 then return r
    MaybeSmall.Unknown

score(value MaybeSmall) in 0 to 1:
    when value is
        k in domain of Small then 1
        .Unknown then 0
",
        library: None,
        registers: 1,
        why: "`Small` never holds 201: `.Unknown` is 201 in the number's register",
    },
    Case {
        label: "nested",
        source: "\
#unrestricted
Small is in 0 to 200
#unrestricted
MaybeSmall is Small or .Unknown
#unrestricted
Nested is .Some(value MaybeSmall) or .Nothing

make(n in 0 to 1000000000) Nested:
    r in 0 to 3: n % 4
    when r is in 1 to 2 then return Nested.Some(value: r)
    when r = 3 then return Nested.Some(value: MaybeSmall.Unknown)
    Nested.Nothing

score(value Nested) in 0 to 1:
    when value is
        .Some(inner) then 1
        .Nothing then 0
",
        library: None,
        registers: 1,
        why: "the inner niche leaves 202 for `.Nothing`, in the same register",
    },
    Case {
        label: "many_members",
        source: "\
#unrestricted
Small is in 0 to 200
#unrestricted
Many is Small or .A or .B or .C or .D

make(n in 0 to 1000000000) Many:
    r in 0 to 3: n % 4
    when r is in 1 to 3 then return r
    Many.D

score(value Many) in 0 to 1:
    when value is
        k in domain of Small then 1
        .A then 0
        .B then 0
        .C then 0
        .D then 0
",
        library: None,
        registers: 1,
        why: "four members beside `Small`, 201 to 204: one range compare tells `Small` apart",
    },
    Case {
        label: "no_data",
        source: "\
#unrestricted
Failure is .Overflow or .DivideByZero

make(n in 0 to 1000000000) Failure:
    r in 0 to 3: n % 4
    when r is in 1 to 3 then return Failure.Overflow
    Failure.DivideByZero

score(value Failure) in 0 to 1:
    when value is
        .Overflow then 1
        .DivideByZero then 0
",
        library: None,
        registers: 1,
        why: "only a tag either way; control",
    },
    Case {
        label: "byte_result",
        source: "\
#unrestricted
Byte is in 0 to 255
#unrestricted
ByteResult is Byte or .Overflow or .DivideByZero

make(n in 0 to 1000000000) ByteResult:
    r in 0 to 3: n % 4
    when r is in 1 to 2 then return r
    when r = 3 then return ByteResult.Overflow
    ByteResult.DivideByZero

score(value ByteResult) in 0 to 1:
    when value is
        k in domain of Byte then 1
        .Overflow then 1
        .DivideByZero then 0
",
        library: None,
        registers: 2,
        why: "`Byte` uses all 256 values: a tag and the number; control",
    },
    Case {
        label: "shape",
        source: "\
#unrestricted
Amount is in 0 to 100
#unrestricted
Shape is .Single(value Amount) or .Pair(first Amount, second Amount)

make(n in 0 to 1000000000) Shape:
    r in 0 to 3: n % 4
    when r is in 1 to 3 then return Shape.Pair(first: r, second: r)
    Shape.Single(value: 0)

score(value Shape) in 0 to 1:
    when value is
        .Pair(first, second) then 1
        .Single(value) then 0
",
        library: None,
        registers: 2,
        why: "`first` never holds 101: `.Single` is 101 there, its value in `second`'s register",
    },
    Case {
        label: "library_arms",
        source: "\
lib.util use Small, above, below, nonzero

#unrestricted
Command is .Read(at Small) or .Write(at Small) or .Seek(at Small) or .Close

make(n in 0 to 1000000000) Command:
    r in 0 to 3: n % 4
    when r = 1 then return Command.Read(at: r)
    when r = 2 then return Command.Write(at: r)
    when r = 3 then return Command.Seek(at: r)
    Command.Close

score(value Command) in 0 to 1:
    when value is
        .Read(at) then above(at)
        .Write(at) then below(at)
        .Seek(at) then nonzero(at)
        .Close then 0
",
        library: Some(
            "\
#unrestricted
Small is in 0 to 9

above(n Small) in 0 to 1: when n > 0 then 1 else 0
below(n Small) in 0 to 1: when n < 5 then 1 else 0
nonzero(n Small) in 0 to 1: when n = 0 then 0 else 1
",
        ),
        registers: 2,
        why: "each arm calls a pure function of another module, which cannot be inlined",
    },
    Case {
        label: "library_twice",
        source: "\
lib.util use Small, above, below, nonzero

#unrestricted
Command is .Read(at Small) or .Write(at Small) or .Seek(at Small) or .Close

make(n in 0 to 1000000000) Command:
    r in 0 to 3: n % 4
    when r = 1 then return Command.Read(at: r)
    when r = 2 then return Command.Write(at: r)
    when r = 3 then return Command.Seek(at: r)
    Command.Close

score(value Command) in 0 to 1:
    when value is
        .Read(at) then above(at) * above(at)
        .Write(at) then below(at) * below(at)
        .Seek(at) then nonzero(at) * nonzero(at)
        .Close then 0
",
        library: Some(
            "\
#unrestricted
Small is in 0 to 9

above(n Small) in 0 to 1: when n > 0 then 1 else 0
below(n Small) in 0 to 1: when n < 5 then 1 else 0
nonzero(n Small) in 0 to 1: when n = 0 then 0 else 1
",
        ),
        registers: 2,
        why: "each arm calls one pure function of another module twice: knowing it pure, LLVM calls it once",
    },
    Case {
        label: "library_chain",
        source: "\
lib.util use Small, above, below, nonzero

#unrestricted
Command is .Read(at Small) or .Write(at Small) or .Seek(at Small) or .Close

make(n in 0 to 1000000000) Command:
    r in 0 to 3: n % 4
    when r = 1 then return Command.Read(at: r)
    when r = 2 then return Command.Write(at: r)
    when r = 3 then return Command.Seek(at: r)
    Command.Close

score(value Command) in 0 to 1:
    when value is
        .Read(at) then above(at) * above(at)
        .Write(at) then below(at) * below(at)
        .Seek(at) then nonzero(at) * nonzero(at)
        .Close then 0
",
        library: Some(
            "\
#unrestricted
Small is in 0 to 9

exceeds(n Small, limit Small) in 0 to 1: when n > limit then 1 else 0
above(n Small) in 0 to 1: exceeds(n, 0)
below(n Small) in 0 to 1: exceeds(5, n)
nonzero(n Small) in 0 to 1: exceeds(n, 0)
",
        ),
        registers: 2,
        why: "each library function calls another of its module: copying the chain lets LLVM inline it all",
    },
];

/// The `n` the scattered program makes its value `index` from: spread over `0..1e9` so that
/// which member it is cannot be predicted from the one before.
fn scattered_input(index: u64) -> u64 {
    (index.wrapping_mul(2_654_435_761) >> 7) % 1_000_000_000
}

/// What the scattered program prints for `rounds` rounds: each value scores 1 when its `n` is
/// not a multiple of 4.
pub fn expected_scattered(rounds: u64) -> u64 {
    rounds
        * (0..SCATTERED_VALUES)
            .filter(|index| scattered_input(*index) % 4 != 0)
            .count() as u64
}

/// Every case computes `score(make(k))` as 1 for three in four `k`.
pub fn expected_total(count: u64) -> u64 {
    (0..count).filter(|k| k % 4 != 0).count() as u64
}

pub struct Built {
    pub directory: tempfile::TempDir,
    /// How many registers `make` returns and `score` takes.
    pub returned: usize,
    pub taken: usize,
    /// Calls `make` then `score` on each value in turn: `make` tests the same member just
    /// before `score` does, so the branch predictor learns `score`'s branches from `make`'s.
    pub program: PathBuf,
    /// Makes [`SCATTERED_VALUES`] values first, then scores all of them in each round: nothing
    /// before `score` tells which member a value is, as when values come from memory.
    pub scattered: PathBuf,
}

/// How many values the scattered program makes, and scores once per round.
pub const SCATTERED_VALUES: u64 = 1 << 20;

fn ginc(arguments: &[&str], package: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(arguments)
        .arg(package)
        .output()
        .expect("ginc runs")
}

/// The registers of `text`, the result or parameter list of a signature, each as LLVM types it:
/// `i8 zeroext` for a byte extended to a register by its bits.
fn registers_in(text: &str) -> Vec<String> {
    let text = text.split(" attributes").next().unwrap_or(text);
    let inner = match (text.find('('), text.rfind(')')) {
        (Some(start), Some(end)) if start < end => &text[start + 1..end],
        _ => text.trim(),
    };
    inner
        .split(", ")
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            part.rsplit(": ")
                .next()
                .unwrap_or(part)
                .trim()
                .replace(" {llvm.zeroext}", " zeroext")
                .replace(" {llvm.signext}", " signext")
        })
        .collect()
}

/// A register's LLVM type, without how it is extended.
fn bare(register: &str) -> &str {
    register.split(' ').next().unwrap_or(register)
}

/// What a driver calls `make` and `score` as: the registers `make` gives back, which `score`
/// takes, and the one `score` gives back.
struct Signatures {
    made: Vec<String>,
    scored: String,
}

impl Signatures {
    /// The type `make` gives back: its one register, or a structure of them.
    fn result(&self) -> String {
        match &self.made[..] {
            [one] => bare(one).to_owned(),
            all => format!(
                "{{ {} }}",
                all.iter().map(|r| bare(r)).collect::<Vec<_>>().join(", ")
            ),
        }
    }

    /// `score`'s parameter list as a declaration gives it.
    fn parameters(&self) -> String {
        self.made.join(", ")
    }

    /// `score`'s result, then the operation that makes it `%scored`, an `i64`, from `%raw`.
    fn scored(&self) -> (String, String) {
        let bits = bare(&self.scored);
        let widen = match (bits, self.scored.ends_with("signext")) {
            ("i64", _) => "  %scored = add i64 %raw, 0\n".to_owned(),
            (bits, true) => format!("  %scored = sext {bits} %raw to i64\n"),
            (bits, false) => format!("  %scored = zext {bits} %raw to i64\n"),
        };
        (bits.to_owned(), widen)
    }
}

/// `case` compiled by `ginc` (`profile`), linked with a driver that loops over it.
pub fn build(case: &Case, profile: &str) -> Built {
    let directory = tempfile::tempdir().expect("temporary directory");
    let root = directory.path();
    let app = root.join("app");
    std::fs::create_dir_all(&app).expect("app directory");
    let mut manifest = "#settings\nmodule: \"app\"\nversion: 0.1.0\n".to_owned();
    if let Some(library) = case.library {
        let util = root.join("lib/util");
        std::fs::create_dir_all(&util).expect("library directory");
        std::fs::write(
            root.join("lib/mod.flask"),
            "#settings\nmodule: \"lib\"\nversion: 0.1.0\n",
        )
        .expect("library manifest");
        std::fs::write(util.join("util.gin"), library).expect("library source");
        manifest.push_str("\n#dependencies\nlib: \"../lib\"\n");
    }
    std::fs::write(app.join("mod.flask"), manifest).expect("manifest");
    std::fs::write(app.join("main.gin"), case.source).expect("source");
    let root = app.as_path();
    let mlir = ginc(&["--emit", "mlir"], root);
    assert!(mlir.status.success(), "{}: {mlir:?}", case.label);
    let mlir = String::from_utf8(mlir.stdout).expect("utf-8");
    let signature = |name: &str| {
        let line = mlir
            .lines()
            .find(|line| line.contains(&format!("func.func @\"app.{name}\"(")))
            .unwrap_or_else(|| panic!("{}: no {name} in\n{mlir}", case.label));
        let (parameters, result) = line.split_once("->").expect("a result");
        (registers_in(parameters), registers_in(result))
    };
    let (_, made) = signature("make");
    let (taken, scored) = signature("score");
    assert_eq!(made, taken, "make returns what score takes");
    let signatures = Signatures {
        made,
        scored: scored.first().cloned().expect("a scored register"),
    };
    let (returned, taken) = (signatures.made.len(), taken.len());
    let objects = root.join("objects");
    let built = ginc(
        &[
            "--emit",
            "obj",
            "--profile",
            profile,
            "--output",
            objects.to_str().unwrap(),
        ],
        root,
    );
    assert!(built.status.success(), "{}: {built:?}", case.label);
    assert_eq!(returned, taken, "make returns what score takes");
    let link = |name: &str, driver: String| {
        let path = root.join(format!("{name}.ll"));
        std::fs::write(&path, driver).expect("driver");
        let program = root.join(name);
        let linked = Command::new("clang")
            .arg("-O2")
            .arg("-Wno-override-module")
            .arg(&path)
            .args(
                std::fs::read_dir(&objects)
                    .expect("objects")
                    .map(|entry| entry.expect("object").path()),
            )
            .arg("-o")
            .arg(&program)
            .output()
            .expect("clang runs");
        assert!(linked.status.success(), "{}: {linked:?}", case.label);
        program
    };
    let program = link("program", driver_ir(&signatures));
    let scattered = link("scattered", scattered_driver_ir(&signatures));
    Built {
        directory,
        returned,
        taken,
        program,
        scattered,
    }
}

/// The total `program` prints for `count` iterations.
pub fn run(program: &Path, count: u64) -> u64 {
    let output = Command::new(program)
        .arg(count.to_string())
        .output()
        .expect("program runs");
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout)
        .expect("utf-8")
        .trim()
        .parse()
        .expect("a total")
}

/// `main(count)`: `total += score(make(k % 1e9))` for `k` below `count`, then print the total.
fn driver_ir(signatures: &Signatures) -> String {
    let returned = signatures.made.len();
    let result = signatures.result();
    let registers = signatures.parameters();
    let (scored, widen) = signatures.scored();
    let parts: String = (0..returned)
        .map(|index| {
            if returned == 1 {
                format!("  %part{index} = add {result} %made, 0\n")
            } else {
                format!("  %part{index} = extractvalue {result} %made, {index}\n")
            }
        })
        .collect();
    let arguments = signatures
        .made
        .iter()
        .enumerate()
        .map(|(index, register)| format!("{register} %part{index}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "\
@format = private constant [6 x i8] c\"%lld\\0A\\00\"
declare {result} @\"app.make\"(i64)
declare {scored} @\"app.score\"({registers})
declare i64 @atol(ptr)
declare i32 @printf(ptr, ...)

define i32 @main(i32 %argc, ptr %argv) {{
entry:
  %slot = getelementptr ptr, ptr %argv, i64 1
  %text = load ptr, ptr %slot
  %count = call i64 @atol(ptr %text)
  br label %loop
loop:
  %k = phi i64 [ 0, %entry ], [ %next, %loop ]
  %total = phi i64 [ 0, %entry ], [ %sum, %loop ]
  %n = srem i64 %k, 1000000000
  %made = call {result} @\"app.make\"(i64 %n)
{parts}  %raw = call {scored} @\"app.score\"({arguments})
{widen}  %sum = add i64 %total, %scored
  %next = add i64 %k, 1
  %more = icmp slt i64 %next, %count
  br i1 %more, label %loop, label %done
done:
  call i32 (ptr, ...) @printf(ptr @format, i64 %sum)
  ret i32 0
}}
"
    )
}

/// `main(rounds)`: make value `i` from `scattered_input(i)` for each `i` below
/// [`SCATTERED_VALUES`] and store its registers, then add up `score` of every stored value, in
/// order, `rounds` times; print the total.
fn scattered_driver_ir(signatures: &Signatures) -> String {
    let registers = signatures.made.len();
    let all = signatures.parameters();
    let result = signatures.result();
    let (scored, widen) = signatures.scored();
    let slots = SCATTERED_VALUES as usize * registers;
    let mut store = String::new();
    let mut load = String::new();
    for (k, register) in signatures.made.iter().enumerate() {
        let bits = bare(register);
        let part = if registers == 1 {
            "%made".to_owned()
        } else {
            store.push_str(&format!("  %part{k} = extractvalue {result} %made, {k}\n"));
            format!("%part{k}")
        };
        store.push_str(&format!(
            "  %at{k} = add i64 %base, {k}\n  %to{k} = getelementptr i64, ptr @values, i64 %at{k}\n  store {bits} {part}, ptr %to{k}\n"
        ));
        load.push_str(&format!(
            "  %from_at{k} = add i64 %read, {k}\n  %from{k} = getelementptr i64, ptr @values, i64 %from_at{k}\n  %held{k} = load {bits}, ptr %from{k}\n"
        ));
    }
    let arguments = signatures
        .made
        .iter()
        .enumerate()
        .map(|(k, register)| format!("{register} %held{k}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "\
@format = private constant [6 x i8] c\"%lld\\0A\\00\"
@values = global [{slots} x i64] zeroinitializer
declare {result} @\"app.make\"(i64)
declare {scored} @\"app.score\"({all})
declare i64 @atol(ptr)
declare i32 @printf(ptr, ...)

define i32 @main(i32 %argc, ptr %argv) {{
entry:
  %slot = getelementptr ptr, ptr %argv, i64 1
  %text = load ptr, ptr %slot
  %rounds = call i64 @atol(ptr %text)
  br label %fill
fill:
  %i = phi i64 [ 0, %entry ], [ %inext, %fill ]
  %spread = mul i64 %i, 2654435761
  %shifted = lshr i64 %spread, 7
  %n = urem i64 %shifted, 1000000000
  %made = call {result} @\"app.make\"(i64 %n)
  %base = mul i64 %i, {registers}
{store}  %inext = add i64 %i, 1
  %filling = icmp ult i64 %inext, {values}
  br i1 %filling, label %fill, label %round
round:
  %r = phi i64 [ 0, %fill ], [ %rnext, %rounded ]
  %before = phi i64 [ 0, %fill ], [ %sum, %rounded ]
  br label %score
score:
  %j = phi i64 [ 0, %round ], [ %jnext, %score ]
  %total = phi i64 [ %before, %round ], [ %sum, %score ]
  %read = mul i64 %j, {registers}
{load}  %raw = call {scored} @\"app.score\"({arguments})
{widen}
  %sum = add i64 %total, %scored
  %jnext = add i64 %j, 1
  %scoring = icmp ult i64 %jnext, {values}
  br i1 %scoring, label %score, label %rounded
rounded:
  %rnext = add i64 %r, 1
  %more = icmp slt i64 %rnext, %rounds
  br i1 %more, label %round, label %done
done:
  call i32 (ptr, ...) @printf(ptr @format, i64 %sum)
  ret i32 0
}}
",
        values = SCATTERED_VALUES,
    )
}
