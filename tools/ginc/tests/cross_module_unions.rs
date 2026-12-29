//! Unions crossing a module boundary: each module works out a union's registers from its own
//! file, so a value one module builds must mean the same in the other. The program learns `n`
//! only when it runs, from the size of what its input is, so nothing is folded at compile time.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]
use std::path::Path;
use std::process::{Command, Stdio};

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Appended to each app: `run(n)` for the `n` its input's size names, one byte of the answer at
/// a time, the low one for a size below 10.
const DRIVER: &str = "
core.os.arm64 use Word
core.os.darwin use File, Opened, Process, duplicate, seek

size(input File) Word:
    end: seek(input, 0, 2)
    closed: input.close
    end.value

#entry
start(process Process):
    asked: when duplicate(0) is
        .Open(input) then size(input)
        .Failed(number) then number
    value: run(asked % 10)
    status: when asked < 10 then value % 256 else value / 256
    process.exit(status)
";

/// `app.run(n)` for each `n` in `0..10`, with `library` as module `lib.util`.
fn run_every_input(library: &str, app: &str) -> Vec<i64> {
    run_with_libraries(&[("lib", library)], app)
}

/// `app.run(n)` for each `n` in `0..10`, with each library `(name, text)` as module
/// `name.util`, every one a dependency of `app`.
fn run_with_libraries(libraries: &[(&str, &str)], app: &str) -> Vec<i64> {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut dependencies = String::new();
    for (name, text) in libraries {
        write(
            root,
            &format!("{name}/mod.flask"),
            &format!("#settings\nmodule: \"{name}\"\nversion: 0.1.0\n"),
        );
        write(root, &format!("{name}/util/util.gin"), text);
        dependencies.push_str(&format!("{name}: \"../{name}\"\n"));
    }
    for package in ["core"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(package);
        std::os::unix::fs::symlink(source.canonicalize().unwrap(), root.join(package)).unwrap();
        dependencies.push_str(&format!("{package}: \"../{package}\"\n"));
    }
    write(
        root,
        "app/mod.flask",
        &format!("#settings\nmodule: \"app\"\nversion: 0.1.0\n\n#dependencies\n{dependencies}"),
    );
    write(root, "app/main.gin", &format!("{app}{DRIVER}"));
    let program = root.join("program");
    let built = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output", program.to_str().unwrap()])
        .arg(root.join("app"))
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let byte = |size: usize| {
        let input = root.join("input");
        std::fs::write(&input, vec![0u8; size]).unwrap();
        let status = Command::new(&program)
            .stdin(Stdio::from(std::fs::File::open(&input).unwrap()))
            .status()
            .unwrap();
        i64::from(status.code().unwrap())
    };
    (0..10).map(|n| byte(n) + 256 * byte(n + 10)).collect()
}

#[test]
fn a_niche_union_passed_where_a_wider_tagged_union_of_another_module_is_expected() {
    let library = "\
#unrestricted
A is in 0 to 9 or .Empty

#unrestricted
Both is A or .Pair(first in 0 to 9, second in 0 to 9)

describe(value Both) in 0 to 99:
    when value is
        k in 0 to 9 then k
        .Empty then 98
        .Pair(first, second) then first + second
";
    let app = "\
lib.util use A, describe

make(n in 0 to 9) A: when n = 0 then .Empty else n + 0

run(n in 0 to 9) in 0 to 99: describe(make(n))
";
    assert_eq!(
        run_every_input(library, app),
        [98, 1, 2, 3, 4, 5, 6, 7, 8, 9]
    );
}

#[test]
fn a_niche_union_passes_through_another_module_and_back() {
    let library = "\
#unrestricted
Small is in 0 to 9

#unrestricted
Slot is .Vacant or .Full(Small)

keep(value Slot) Slot: value
";
    let app = "\
lib.util use Small, Slot, keep

make(n in 0 to 9) Slot: when n = 0 then .Vacant else .Full(n)

run(n in 0 to 9) in 0 to 99:
    when keep(make(n)) is
        .Full(k) then k + 10
        .Vacant then 50
";
    assert_eq!(
        run_every_input(library, app),
        [50, 11, 12, 13, 14, 15, 16, 17, 18, 19]
    );
}

#[test]
fn a_generic_niche_union_made_in_another_module_is_matched_and_passed_back() {
    let library = "\
#unrestricted
Small is in 0 to 9

Slot(element) is .Vacant or .Full(element)

fill(n in 0 to 9) Slot(Small):
    when n = 0 return .Vacant
    .Full(n)

count(value Slot(Small)) in 0 to 9:
    when value is
        .Full(k) then k
        .Vacant then 0
";
    let app = "\
lib.util use fill, count

run(n in 0 to 9) in 0 to 99:
    when fill(n) is
        .Full(k) then k + count(fill(n))
        .Vacant then 50
";
    assert_eq!(
        run_every_input(library, app),
        [50, 2, 4, 6, 8, 10, 12, 14, 16, 18]
    );
}

/// A library that only passes an instance of its generic union along, never building one, still
/// lowers: what the instance's members are comes from the union, not from a construction.
#[test]
fn a_library_passes_along_an_instance_of_its_generic_union_it_never_builds() {
    let library = "\
#unrestricted
Small is in 0 to 9

Slot(element) is .Vacant or .Full(element)

keep(value Slot(Small)) Slot(Small): value
";
    let app = "\
lib.util use Small, Slot, keep

make(n in 0 to 9) Slot(Small): when n = 0 then .Vacant else .Full(n)

run(n in 0 to 9) in 0 to 99:
    when keep(make(n)) is
        .Full(k) then k + 10
        .Vacant then 50
";
    assert_eq!(
        run_every_input(library, app),
        [50, 11, 12, 13, 14, 15, 16, 17, 18, 19]
    );
}

/// A function of another module is typed in that module's instance table. Each dependency's
/// instances are interned into the importer's table in `use` order, so the first dependency's
/// ids happen to match the importer's and every later one's are offset: a parameter type read
/// in the importer's table names some other type there. Union arguments to both of two
/// dependencies, in both orders, are placed by the callee's own view of its union.
#[test]
fn a_union_argument_reaches_the_second_dependency_in_its_form() {
    let first = "\
#unrestricted
A is in 0 to 9 or .Empty

#unrestricted
Both is A or .Pair(first in 0 to 9, second in 0 to 9)

describe(value Both) in 0 to 99:
    when value is
        k in 0 to 9 then k
        .Empty then 98
        .Pair(first, second) then first + second
";
    let second = "\
#unrestricted
Q is in 0 to 9 or .Nothing

#unrestricted
Wider is Q or .Many(first in 0 to 9, second in 0 to 9, third in 0 to 9)

measure(value Wider) in 0 to 99:
    when value is
        k in 0 to 9 then k + 20
        .Nothing then 97
        .Many(first, second, third) then first + second + third

count(value Q) in 0 to 99:
    when value is
        k in 0 to 9 then k + 40
        .Nothing then 96
";
    let body = "\
make(n in 0 to 9) A: when n = 0 then .Empty else n + 0
quantity(n in 0 to 9) Q: when n = 0 then .Nothing else n + 0

run(n in 0 to 9) in 0 to 999: describe(make(n)) + measure(quantity(n)) * 2 + count(quantity(n)) * 4
";
    let expected: Vec<i64> = (0..10)
        .map(|n| {
            if n == 0 {
                98 + 97 * 2 + 96 * 4
            } else {
                n + (n + 20) * 2 + (n + 40) * 4
            }
        })
        .collect();
    let uses = [
        "alpha.util use A, describe\n",
        "beta.util use Q, measure, count\n",
    ];
    let libraries = [("alpha", first), ("beta", second)];
    for order in [[0, 1], [1, 0]] {
        let app = format!("{}{}\n{body}", uses[order[0]], uses[order[1]]);
        assert_eq!(run_with_libraries(&libraries, &app), expected, "{app}");
    }
}
