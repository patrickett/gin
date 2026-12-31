//! Generic functions and methods of generic types are lowered by monomorphization: one machine
//! function per concrete instantiation, found from the module that uses it. The exit status of
//! `start(n)` is what each program observes.
#[path = "support/package.rs"]
mod support;
use std::path::Path;
use std::process::{Command, Output};

fn write(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn package(main: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    write(
        directory.path(),
        "mod.flask",
        "#settings\nmodule: \"mono\"\nversion: 0.1.0\n",
    );
    write(directory.path(), "main.gin", main);
    directory
}

fn ginc(arguments: &[&str], package: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(arguments)
        .arg(package)
        .output()
        .unwrap()
}

fn mlir(main: &str) -> String {
    let output = ginc(&["--emit", "mlir"], package(main).path());
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn fails(main: &str) -> String {
    let output = ginc(&["--emit", "mlir"], package(main).path());
    assert!(!output.status.success(), "{output:?}");
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// What the program built from `root` exits with when its entry is given each input.
fn build_and_run(directory: &Path, root: &Path, inputs: &[usize]) -> Vec<Option<i32>> {
    let program = directory.join("program");
    let built = ginc(
        &["--emit", "exe", "--output", program.to_str().unwrap()],
        root,
    );
    assert!(built.status.success(), "{built:?}");
    inputs
        .iter()
        .map(|input| support::status(&program, *input))
        .collect()
}

fn run(main: &str, inputs: &[usize]) -> Vec<Option<i32>> {
    let directory = tempfile::tempdir().unwrap();
    support::write_program(directory.path(), "mono", main);
    build_and_run(directory.path(), directory.path(), inputs)
}

/// What `start(n)` exits with for each of `inputs`, as `expected` says.
fn statuses(inputs: &[usize], expected: impl Fn(usize) -> i32) -> Vec<Option<i32>> {
    inputs.iter().map(|n| Some(expected(*n))).collect()
}

/// How many functions the MLIR defines whose symbol contains `needle`.
fn definitions(text: &str, needle: &str) -> usize {
    text.lines()
        .filter(|line| line.contains("func.func @") && line.contains(needle))
        .count()
}

const WORD: &str = "#unrestricted\nWord has value in 0 to 255\n\n";

#[test]
fn a_generic_identity_returns_what_it_is_given() {
    let source = format!(
        "{WORD}id(element, x element) element: return x\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    w := id(Word, Word(value: n + 7))\n    return w.value\n"
    );
    let inputs = [0, 4, 9];
    assert_eq!(run(&source, &inputs), statuses(&inputs, |n| n as i32 + 7));
    let text = mlir(&source);
    assert_eq!(definitions(&text, "mono.id<mono.Word>"), 1, "{text}");
    // The template itself has no machine form.
    assert_eq!(definitions(&text, "\"mono.id\""), 0, "{text}");
}

#[test]
fn one_instance_serves_every_call_with_the_same_arguments() {
    let source = format!(
        "{WORD}id(element, x element) element: return x\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    a := id(Word, Word(value: n))\n    b := id(Word, Word(value: 9))\n    return a.value + b.value\n"
    );
    let inputs = [0, 7];
    assert_eq!(run(&source, &inputs), statuses(&inputs, |n| n as i32 + 9));
    assert_eq!(definitions(&mlir(&source), "mono.id<mono.Word>"), 1);
}

#[test]
fn instances_are_linkonce_so_that_every_module_may_emit_them() {
    let source = format!(
        "{WORD}id(element, x element) element: return x\n\n#entry\nstart() in 0 to 255:\n    w := id(Word, Word(value: 7))\n    return w.value\n"
    );
    assert!(mlir(&source).contains("llvm.linkage = #llvm.linkage<linkonce_odr>"));
}

#[test]
fn methods_of_a_generic_record_swap_its_fields_for_each_element_type() {
    let source = format!(
        "{WORD}#unrestricted\nByte has value in 0 to 15\n\nPair(element) has\n    left element\n    right element\n\n    swap(self) Pair(element):\n        self is Pair(left, right)\n        Pair(left: right, right: left)\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    p := Pair(left: Word(value: 3), right: Word(value: n))\n    p.swap() is Pair(left, right)\n    q := Pair(left: Byte(value: 1), right: Byte(value: 2))\n    q.swap() is Pair(a: left, b: right)\n    return left.value * 10 + a.value\n"
    );
    let inputs = [0, 9];
    assert_eq!(
        run(&source, &inputs),
        statuses(&inputs, |n| n as i32 * 10 + 2)
    );
    let text = mlir(&source);
    assert_eq!(definitions(&text, "Pair.swap<mono.Word>"), 1, "{text}");
    assert_eq!(definitions(&text, "Pair.swap<mono.Byte>"), 1, "{text}");
}

const MEASURE: &str = "Measure has
    measure(self) in 0 to 100

#unrestricted
Small is in 0 to 9
Small has Measure
    measure(self) in 0 to 100: self + 5

#unrestricted
Big is in 0 to 9
Big has Measure
    measure(self) in 0 to 100: self + 50

weigh(element has Measure, item element) in 0 to 100:
    return element.measure(item)

";

#[test]
fn a_bounded_call_reaches_the_method_of_the_type_given() {
    let source = format!(
        "{MEASURE}#entry\nstart(n in 0 to 9) in 0 to 255:\n    s Small := n\n    b Big := 4\n    x in 0 to 100: weigh(Small, s)\n    y in 0 to 100: weigh(Big, b)\n    return x + y\n"
    );
    let inputs = [0, 4, 9];
    assert_eq!(run(&source, &inputs), statuses(&inputs, |n| n as i32 + 59));
    let text = mlir(&source);
    assert_eq!(definitions(&text, "mono.weigh<mono.Small>"), 1, "{text}");
    assert_eq!(definitions(&text, "mono.weigh<mono.Big>"), 1, "{text}");
    assert!(text.contains("call @\"mono.Small.measure\""), "{text}");
    assert!(text.contains("call @\"mono.Big.measure\""), "{text}");
}

const GAUGE: &str = "\
Gauge has
    reading(self ref) in 0 to 100

#unrestricted
Small is in 0 to 9
Small has Gauge
    reading(self ref) in 0 to 100: self + 5

#unrestricted
Big is in 0 to 9
Big has Gauge
    reading(self ref) in 0 to 100: self + 50

#unrestricted
Holder(element has Gauge) has Gauge
    inner element
    reading(self ref) in 0 to 100: self.inner.reading

";

#[test]
fn a_bounded_call_on_a_field_of_the_parameter_type_reaches_the_method_of_the_type_given() {
    let source = format!(
        "{GAUGE}#entry\nstart(n in 0 to 9) in 0 to 255:\n    b Big := n\n    s Small := n\n    hb := Holder(inner: b)\n    hs := Holder(inner: s)\n    x in 0 to 100: hb.reading\n    y in 0 to 100: hs.reading\n    return x + y\n"
    );
    let inputs = [0, 4, 9];
    assert_eq!(
        run(&source, &inputs),
        statuses(&inputs, |n| 2 * n as i32 + 55)
    );
    let text = mlir(&source);
    assert_eq!(
        definitions(&text, "mono.Holder.reading<mono.Big>"),
        1,
        "{text}"
    );
    assert_eq!(
        definitions(&text, "mono.Holder.reading<mono.Small>"),
        1,
        "{text}"
    );
    assert!(text.contains("call @\"mono.Big.reading\""), "{text}");
    assert!(text.contains("call @\"mono.Small.reading\""), "{text}");
    let returned = source.replace(": self.inner.reading", ": return self.inner.reading");
    assert_ne!(returned, source);
    assert_eq!(
        run(&returned, &inputs),
        statuses(&inputs, |n| 2 * n as i32 + 55)
    );
}

const HTML: &str = "\
#unrestricted
Size is in 0 to 65524

Html has
    size(self ref) Size

#unrestricted
Text has Html
    length in 0 to 1000
    size(self ref) Size: self.length

#unrestricted
Div(child has Html) has Html
    inner child
    size(self ref) Size:
        reported in domain of Size: self.inner.size
        total in 0 to 65535: 11 + reported
        return when total is in 0 to 65524 then total else 65524

";

#[test]
fn nested_generic_holders_each_call_the_method_of_their_own_child() {
    let source = format!(
        "{HTML}#entry\nstart(n in 0 to 9) in 0 to 255:\n    t := Text(length: n)\n    d := Div(inner: t)\n    dd := Div(inner: d)\n    size in domain of Size: dd.size\n    return when size is in 0 to 255 then size else 255\n"
    );
    let inputs = [0, 4, 9];
    assert_eq!(run(&source, &inputs), statuses(&inputs, |n| n as i32 + 22));
    let text = mlir(&source);
    assert_eq!(definitions(&text, "mono.Div.size<mono.Text>"), 1, "{text}");
    assert_eq!(
        definitions(&text, "mono.Div.size<mono.Div<mono.Text>>"),
        1,
        "{text}"
    );
    assert!(text.contains("call @\"mono.Text.size\""), "{text}");
}

#[test]
fn a_type_that_does_not_provide_the_bound_is_refused_where_it_is_given() {
    let source = format!(
        "{MEASURE}#unrestricted\nPlain is in 0 to 9\n\n#entry\nstart() in 0 to 255:\n    p Plain := 1\n    x in 0 to 100: weigh(Plain, p)\n    return x\n"
    );
    let report = fails(&source);
    assert!(report.contains("trait-not-provided"), "{report}");
}

#[test]
fn a_generic_entry_is_refused() {
    let report = fails("#entry\nstart(element) in 0 to 255: return 1\n");
    assert!(
        report.contains("a generic function cannot be the `#entry`"),
        "{report}"
    );
}

#[test]
fn a_generic_union_is_built_and_matched_in_generic_functions() {
    let source = format!(
        "{MEASURE}Step(element) is .Yield(element) or .Done\n\nwrap(element, value element) Step(element): .Yield(value)\n\nrewrap(element, step Step(element)) Step(element):\n    return when step is\n        .Yield(value) then .Yield(value)\n        .Done then .Done\n\nmeasure_step(element has Measure, step Step(element)) in 0 to 100:\n    return when step is\n        .Yield(value) then element.measure(value)\n        .Done then 3\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    b Big := n\n    s := wrap(Big, b)\n    t := rewrap(Big, s)\n    return measure_step(Big, t)\n"
    );
    let inputs = [0, 6];
    assert_eq!(run(&source, &inputs), statuses(&inputs, |n| n as i32 + 50));
    let text = mlir(&source);
    for name in ["wrap", "rewrap", "measure_step"] {
        assert_eq!(
            definitions(&text, &format!("mono.{name}<mono.Big>")),
            1,
            "{text}"
        );
    }
}

#[test]
fn a_generic_that_calls_another_with_a_different_instantiation() {
    let source = format!(
        "{WORD}#unrestricted\nPair(element) has\n    left element\n    right element\n\ninner(shape, p shape) shape: return p\n\nouter(element, a element, b element) Pair(element):\n    return inner(Pair(element), Pair(left: a, right: b))\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    r := outer(Word, Word(value: 4), Word(value: n))\n    r is Pair(l: left, m: right)\n    return m.value\n"
    );
    let inputs = [0, 6];
    assert_eq!(run(&source, &inputs), statuses(&inputs, |n| n as i32));
    let text = mlir(&source);
    assert_eq!(definitions(&text, "mono.outer<mono.Word>"), 1, "{text}");
    assert_eq!(
        definitions(&text, "mono.inner<mono.Pair<mono.Word>>"),
        1,
        "{text}"
    );
}

/// Changed: this expected a refusal ("needs 8 registers") for `Pair(Wide)`, the 4-register-limit
/// behaviour. The limit is now 16 and a record over it is passed by address, so neither the
/// 8-register instance nor an 18-register one (nine fields twice) is refused. The test now holds
/// the wide instance to its run: it is lowered through memory (an `llvm.alloca`, no 18-register
/// signature) and the program exits with the field it read. The refusal that remains for
/// non-instance signatures is in `crates/lower` (`passes a value of N registers`).
#[test]
fn an_instance_wider_than_the_registers_is_passed_by_address() {
    let source = "#unrestricted\nWide has\n    a in 0 to 9\n    b in 0 to 9\n    c in 0 to 9\n    d in 0 to 9\n    e in 0 to 9\n    f in 0 to 9\n    g in 0 to 9\n    h in 0 to 9\n    i in 0 to 9\n\nPair(element) has\n    left element\n    right element\n\nid(element, x element) element: return x\n\nmake(n in 0 to 9) in 0 to 9:\n    p := id(Pair(Wide), Pair(left: Wide(a: n, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: 9), right: Wide(a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: n)))\n    p is Pair(l: left, r: right)\n    return when l.a = r.i then l.a else 0\n\n#entry\nstart(n in 0 to 9) in 0 to 255: return make(n)\n";
    let text = mlir(source);
    assert!(text.contains("id<mono.Pair<mono.Wide>>"), "{text}");
    assert!(text.contains("llvm.alloca"), "{text}");
    assert!(!text.contains("%arg0_17"), "{text}");
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    assert_eq!(run(source, &[1, 8]), [Some(1), Some(8)]);
}

#[test]
fn an_instance_of_eight_registers_is_within_the_limit() {
    let source = "#unrestricted\nWide has\n    a in 0 to 9\n    b in 0 to 9\n    c in 0 to 9\n    d in 0 to 9\n\nPair(element) has\n    left element\n    right element\n\nid(element, x element) element: return x\n\nmake(n in 0 to 9) in 0 to 9:\n    p := id(Pair(Wide), Pair(left: Wide(a: n, b: 2, c: 3, d: 4), right: Wide(a: 1, b: 2, c: 3, d: n)))\n    p is Pair(l: left, r: right)\n    return when l.a = r.d then l.a else 0\n\n#entry\nstart(n in 0 to 9) in 0 to 255: return make(n)\n";
    assert!(mlir(source).contains("id<mono.Pair<mono.Wide>>"));
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    assert_eq!(run(source, &[1, 8]), [Some(1), Some(8)]);
}

/// A number parameter read in a body is the number of each instance, and `[element; count]` the
/// array of that many elements, for a free function and for a method of a type.
#[test]
fn a_number_parameter_is_the_number_each_instance_is_given() {
    let source = "\
#unrestricted
Byte is in 0 to 255

last(count in 1 to 8, bytes [Byte; count]) in 0 to 263:
    number in domain of Byte: bytes.[count - 1]
    for byte in bytes do
        ()
    number + count

Bytes(count in 1 to 8) has
    items [Byte; count]

    size(self ref) in 1 to 8: count

    end(self):
        self is Bytes(items)
        for item in items do
            ()
        return

#entry
start(n in 0 to 9) in 0 to 1000:
    three: last([1 as Byte, 2 as Byte, n as Byte])
    two: last([10 as Byte, 20 as Byte])
    held: Bytes(items: [7 as Byte, 8 as Byte, 9 as Byte, 10 as Byte])
    size: held.size
    held.end
    three + two * 2 + size * 10
";
    let text = mlir(source);
    assert_eq!(definitions(&text, "last<"), 2, "{text}");
    let inputs = [0, 9];
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    assert_eq!(
        run(source, &inputs),
        statuses(&inputs, |n| n as i32 + 3 + 22 * 2 + 40)
    );
}

#[test]
fn an_instance_is_named_by_the_numbers_written_and_works_out_its_lengths() {
    let source = "\
#unrestricted
Byte is in 0 to 255

pad(n in 1 to 255, words [Byte; n]) [Byte; 2 * n + 3]:
    file: [0 as Byte; 2 * n + 3]
    for k in 0 to n - 1 do
        file.[2 * k + 1] :: words.[k]
    file

last(n in 1 to 255, words [Byte; n]) in 0 to 255:
    padded: pad(words)
    value in domain of Byte: padded.[2 * n - 1]
    value

#entry
start(n in 0 to 9) in 0 to 255:
    words [Byte; 3]: [5, 6, n]
    last(words)
";
    let text = mlir(source);
    assert_eq!(definitions(&text, "mono.pad<i<3..3>>"), 1, "{text}");
    assert_eq!(definitions(&text, "mono.last<i<3..3>>"), 1, "{text}");
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    assert_eq!(run(source, &[0, 7]), [Some(0), Some(7)]);
}

#[test]
fn lowering_twice_gives_the_same_text() {
    let source = format!(
        "{MEASURE}#entry\nstart() in 0 to 255:\n    s Small := 4\n    b Big := 4\n    x in 0 to 100: weigh(Small, s)\n    y in 0 to 100: weigh(Big, b)\n    return x + y\n"
    );
    assert_eq!(mlir(&source), mlir(&source));
}

fn two_packages(library: &str, app: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    write(
        root,
        "lib/mod.flask",
        "#settings\nmodule: \"lib\"\nversion: 0.1.0\n",
    );
    write(root, "lib/util/util.gin", library);
    write(
        root,
        "app/mod.flask",
        &format!("{}lib: '../lib'\n", support::manifest("app")),
    );
    write(root, "app/main.gin", &support::exiting(app));
    support::link_libraries(&root.join("app"));
    directory
}

const LIBRARY: &str = "id(element, x element) element: return x

Pair(element) has
    left element
    right element

    swap(self) Pair(element):
        self is Pair(left, right)
        Pair(left: right, right: left)

Measure has
    measure(self) in 0 to 100

#unrestricted
Item is in 0 to 9
Item has Measure
    measure(self) in 0 to 100: return 33

#unrestricted
Tag has value in 0 to 255

weigh(element has Measure, item element) in 0 to 100:
    return element.measure(item)

local_tag() in 0 to 255:
    t := id(Tag, Tag(value: 5))
    return t.value
";

#[test]
fn a_generic_of_another_module_is_instantiated_with_a_type_of_this_one() {
    let app = "lib.util use id\nlib.util use Pair\n\n#unrestricted\nWord has value in 0 to 255\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    w := id(Word, Word(value: n))\n    p := Pair(left: Word(value: 1), right: Word(value: 2))\n    p.swap() is Pair(l: left, r: right)\n    return w.value + l.value * 10\n";
    let directory = two_packages(LIBRARY, app);
    let root = directory.path().join("app");
    let inputs = [0, 7];
    assert_eq!(
        build_and_run(directory.path(), &root, &inputs),
        statuses(&inputs, |n| n as i32 + 20)
    );
    let output = ginc(&["--emit", "mlir"], &root);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("@\"lib.util.id<app.Word>\""), "{text}");
    assert!(text.contains("@\"lib.util.Pair.swap<app.Word>\""), "{text}");
}

#[test]
fn a_bound_of_another_module_resolves_to_the_provider_in_its_home() {
    let app = "lib.util use id\nlib.util use Item\nlib.util use Tag\nlib.util use weigh\nlib.util use local_tag\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    t := id(Tag, Tag(value: n))\n    i Item := n\n    k in 0 to 100: weigh(Item, i)\n    return t.value + k + local_tag()\n";
    let directory = two_packages(LIBRARY, app);
    let root = directory.path().join("app");
    let inputs = [0, 7];
    assert_eq!(
        build_and_run(directory.path(), &root, &inputs),
        statuses(&inputs, |n| n as i32 + 33 + 5)
    );
}

/// Both modules instantiate `id` with the library's `Tag`: each emits it, and the executable
/// holds one.
#[test]
fn an_instance_both_modules_need_links_to_one_copy() {
    let app = "lib.util use id\nlib.util use Tag\nlib.util use local_tag\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    t := id(Tag, Tag(value: n))\n    return t.value + local_tag()\n";
    let directory = two_packages(LIBRARY, app);
    let root = directory.path().join("app");
    let inputs = [0, 7];
    assert_eq!(
        build_and_run(directory.path(), &root, &inputs),
        statuses(&inputs, |n| n as i32 + 5)
    );
    let symbols = Command::new("nm")
        .arg(directory.path().join("program"))
        .output()
        .unwrap();
    let symbols = String::from_utf8(symbols.stdout).unwrap();
    assert_eq!(
        symbols.matches("lib.util.id<lib.util.Tag>").count(),
        1,
        "{symbols}"
    );
}

#[test]
fn an_inferred_free_call_requests_the_same_instance_as_a_written_one() {
    let source = format!(
        "{WORD}id(element, x element) element: return x\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    a := id(Word(value: n))\n    b := id(Word, Word(value: 9))\n    return a.value + b.value\n"
    );
    let inputs = [0, 7];
    assert_eq!(run(&source, &inputs), statuses(&inputs, |n| n as i32 + 9));
    let text = mlir(&source);
    assert_eq!(definitions(&text, "mono.id<mono.Word>"), 1, "{text}");
}

#[test]
fn a_function_of_a_generic_type_called_through_the_type_infers_its_arguments() {
    let source = format!(
        "{WORD}#unrestricted\nPair(element) has\n    left element\n    right element\n\n    make(left element, right element) Pair(element): return Pair(left: left, right: right)\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    p := Pair.make(Word(value: 3), Word(value: n))\n    q := Pair(Word).make(Word(value: 1), Word(value: 2))\n    p is Pair(a: left, b: right)\n    q is Pair(c: left, d: right)\n    return b.value * 10 + c.value\n"
    );
    let inputs = [0, 9];
    assert_eq!(
        run(&source, &inputs),
        statuses(&inputs, |n| n as i32 * 10 + 1)
    );
    let text = mlir(&source);
    assert_eq!(definitions(&text, "Pair.make<mono.Word>"), 1, "{text}");
}

#[test]
fn self_builds_the_receiver_type_inside_a_generic_method() {
    let source = format!(
        "{WORD}#unrestricted\nPair(element) has\n    left element\n    right element\n\n    flipped(self) Self:\n        self is Pair(left, right)\n        return Self(left: right, right: left)\n\n#entry\nstart(n in 0 to 9) in 0 to 255:\n    p := Pair(left: Word(value: 3), right: Word(value: n))\n    q := p.flipped()\n    return q.left.value\n"
    );
    let inputs = [0, 9];
    assert_eq!(run(&source, &inputs), statuses(&inputs, |n| n as i32));
}

#[test]
fn a_generic_function_builds_both_instances_of_a_case() {
    // `Maybe(Maybe(element))` holds its own `.None` and its argument's, told apart at run time.
    let source = "\
#unrestricted
Point has x in 0 to 9

#unrestricted
Maybe(x) is x or .None

wrap(element, m Maybe(element), n in 0 to 9) Maybe(Maybe(element)): when n = 9 then .None else when n = 8 then Maybe(element).None else m

inner(n in 0 to 9) Maybe(Point): when n = 0 then .None else Point(x: n)

pick(n in 0 to 9) in 0 to 20:
    when wrap(Point, inner(n), n) is
        Point(x) then x
        Maybe(Point).None then 10
        .None then 20

#entry
start(n in 0 to 9) in 0 to 255: pick(n)
";
    let inputs: Vec<usize> = (0..10).collect();
    assert_eq!(
        run(source, &inputs),
        statuses(&inputs, |n| match n {
            0 | 8 => 10,
            9 => 20,
            n => n as i32,
        })
    );
}
