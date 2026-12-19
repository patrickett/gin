//! A returned element borrow must retain the original array element's address.
#[path = "support/package.rs"]
mod support;
use std::process::Command;

const MAIN: &str = include_str!("mutable_element_borrow/main.gin");

#[test]
fn records_and_emits_a_returned_mutable_element_borrow() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("main.gin");
    std::fs::write(&input, MAIN).unwrap();
    for emit in ["check", "mlir"] {
        let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
            .args(["--emit", emit])
            .arg(&input)
            .output()
            .unwrap();
        assert!(output.status.success(), "{emit}: {output:?}");
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn runs(source: &str, expected: &[(usize, i32)]) {
    runs_package(source, None, expected);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn runs_package(source: &str, library: Option<&str>, expected: &[(usize, i32)]) {
    for profile in ["debug", "release"] {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        support::write_program(root, "app", source);
        if let Some(library) = library {
            std::fs::create_dir(root.join("cells")).unwrap();
            std::fs::write(root.join("cells/cells.gin"), library).unwrap();
        }
        let program = root.join("program");
        // A second build of the same package must preserve the mutation too.
        for _ in 0..2 {
            let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
                .args(["--profile", profile, "--emit", "exe", "--output"])
                .arg(&program)
                .arg(root)
                .env_remove("GIN_PROFILE_JSON")
                .env_remove("GINC_TIMINGS")
                .env_remove("GINC_FAST_LLVM")
                .output()
                .unwrap();
            assert!(output.status.success(), "{profile}: {output:?}");
            for &(input, status) in expected {
                assert_eq!(
                    support::status(&program, input),
                    Some(status),
                    "{profile}: {input}"
                );
            }
        }
    }
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_returned_borrow_mutates_the_original_array_element() {
    runs(MAIN, &[(2, 42), (9, 49)]);
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_returned_borrow_preserves_its_address_across_a_module_boundary() {
    let (library, main) = MAIN.split_once("set_first").unwrap();
    let main = format!("app.cells use Cell, first\n\nset_first{main}");
    runs_package(&main, Some(library), &[(2, 42), (9, 49)]);
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn element_places_survive_wrappers_repeated_writes_and_mut_calls_but_deref_copies() {
    runs(
        "\
#unrestricted
Inner has
    left in 0 to 255
    right in 0 to 255

#unrestricted
Cell has
    inner Inner
    wide in 0 to 65535

element(cells mut [Cell; 3]) mut Cell:
    return mut cells.[1]

via(cells mut [Cell; 3]) mut Cell:
    return element(cells)

peek(cells ref [Cell; 3]) ref Cell:
    return ref cells.[1]

bump(cell mut Cell):
    cell.inner.right :: 2
    cell.wide :: 513
    return

update(cells mut [Cell; 3], left in 0 to 255):
    cell: via(cells)
    cell.inner.left :: left
    cell.inner.right :: 1
    bump(cell)
    copy: deref cell
    copy.inner.left :: 99
    return

same(seen in 0 to 65535, wanted in 0 to 65535) in 0 to 1:
    when seen = wanted then 1 else 0

#entry
start(n in 0 to 9) in 0 to 255:
    cells: [Cell(inner: Inner(left: n, right: 0), wide: 0); 3]
    update(cells, n + 40)
    cell: deref peek(cells)
    before: deref cells.[0]
    after: deref cells.[2]
    same(cell.inner.left, n + 40) + same(cell.inner.right, 2) +
        same(cell.wide, 513) + same(before.inner.left, n) +
        same(before.wide, 0) + same(after.inner.right, 0) + same(after.wide, 0)
",
        &[(0, 7), (9, 7)],
    );
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn a_local_mutable_element_borrow_writes_through_to_the_array() {
    runs(
        MAIN.replace("cell: first(cells)", "cell: mut cells.[0]")
            .as_str(),
        &[(2, 42), (9, 49)],
    );
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn an_ordinary_element_read_is_a_copy_not_a_mutable_borrow() {
    runs(
        "\
#unrestricted
Cell has value in 0 to 255

#entry
start(n in 0 to 9) in 0 to 255:
    cells: [Cell(value: n)]
    copy: cells.[0]
    copy.value :: 42
    actual: deref cells.[0]
    actual.value
",
        &[(0, 0), (9, 9)],
    );
}

#[test]
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn reordered_record_fields_do_not_overlap_adjacent_elements() {
    runs(
        "\
#unrestricted
Cell has
    left in 0 to 255
    wide in 0 to 65535
    right in 0 to 255

first(cells mut [Cell; 3]) mut Cell:
    mut cells.[0]

update(cells mut [Cell; 3]):
    cell: first(cells)
    cell.right :: 42
    return

#entry
start(n in 0 to 9) in 0 to 255:
    cells: [Cell(left: n, wide: 0, right: 0); 3]
    update(cells)
    next: deref cells.[1]
    next.left
",
        &[(0, 0), (9, 9)],
    );
}

#[test]
fn generic_borrowing_calls_fail_closed_until_their_address_abi_is_recorded() {
    refuses_unrecorded_borrowing_call(
        "\
#unrestricted
Cell has value in 0 to 255

peek(unused Type, cells ref [Cell; 1]) ref Cell:
    ref cells.[0]

read(cells ref [Cell; 1]) in 0 to 255:
    cell: deref peek(Cell, cells)
    cell.value
",
    );
}

#[test]
fn infix_borrowing_calls_fail_closed_until_their_address_abi_is_recorded() {
    refuses_unrecorded_borrowing_call(
        "\
#unrestricted
Cell has value in 0 to 255

#unrestricted
Holder has
    cells ref [Cell; 1]
    #infix('+')
    pick(self ref, index in 0 to 0) ref Cell:
        ref self.cells.[index]

read(cells ref [Cell; 1]) in 0 to 255:
    holder: Holder(cells: ref cells)
    cell: deref (holder + 0)
    cell.value
",
    );
}

fn refuses_unrecorded_borrowing_call(source: &str) {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("main.gin");
    std::fs::write(&input, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "mlir"])
        .arg(&input)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("no executable body was recorded"),
        "{output:?}"
    );
}
