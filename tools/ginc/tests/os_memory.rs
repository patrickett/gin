//! `core.os.memory`, compiled and run: a program takes memory from the operating system and gives it
//! back without vouching for anything itself.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::path::Path;
use std::process::Command;

const PRELUDE: &str = "\
core.memory use Apart, Carved, Empty, Joined, Region, Room, Taken, carve, dissolve, fill, join, release, take
core.os.memory use Lease, Reserved, Returned, give_back, leak, reserve

Token has
    n in 0 to 9
    end(self) in 0 to 9:
        self is Token(n)
        n

finish(held Lease, block Region) in 0 to 1:
    when give_back(held, block) is
        .Done then 0
        .Kept(kept)
            kept is Reserved(lease, memory)
            leak(lease)
            span: dissolve(memory)
            1

settle(lease Lease, front Region, back Region) in 0 to 1:
    when join(front, back) is
        .One(whole) then finish(lease, whole)
        .Two(parts)
            parts is Apart(first, second)
            span: dissolve(second)
            finish(lease, first)

";

const WHOLE: &str = "\
stored(lease Lease, empty Empty(Token), rest Region) in 0 to 19:
    full: fill(Token, empty, Token(n: 7))
    take(Token, full) is Taken(value, slot)
    kept: settle(lease, release(Token, slot), rest)
    seen: value.end
    when kept = 0 then seen else seen + 10

#entry
start() in 0 to 255:
    reserve(16) is Reserved(lease, memory)
    when carve(Token, memory) is
        .Cut(room)
            room is Room(slot, rest)
            stored(lease, slot, rest)
        .Whole(rest) then finish(lease, rest) + 100
";

const PART: &str = "\
#entry
start() in 0 to 255:
    reserve(16) is Reserved(lease, memory)
    when carve(Token, memory) is
        .Cut(room)
            room is Room(slot, rest)
            span: dissolve(release(Token, slot))
            finish(lease, rest) + 40
        .Whole(rest) then finish(lease, rest) + 100
";

fn build(main: &str) -> (tempfile::TempDir, std::process::Output) {
    let directory = tempfile::tempdir().unwrap();
    let root: &Path = directory.path();
    for package in ["core"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(package);
        std::os::unix::fs::symlink(source.canonicalize().unwrap(), root.join(package)).unwrap();
    }
    std::fs::write(root.join("main.gin"), format!("{PRELUDE}{main}")).unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n\n#dependencies\ncore: \"./core\"\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(root.join("program"))
        .arg(root)
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap();
    (directory, output)
}

fn runs(main: &str) -> Option<i32> {
    let (directory, output) = build(main);
    assert!(output.status.success(), "{output:?}");
    Command::new(directory.path().join("program"))
        .status()
        .unwrap()
        .code()
}

fn refused(main: &str, code: &str) {
    let (_directory, output) = build(main);
    assert!(!output.status.success(), "{main}");
    let messages = String::from_utf8_lossy(&output.stderr).into_owned()
        + &String::from_utf8_lossy(&output.stdout);
    assert!(messages.contains(code), "{main}\n{messages}");
}

#[test]
fn memory_is_reserved_used_and_given_back_whole() {
    assert_eq!(runs(WHOLE), Some(7));
}

#[test]
fn a_part_of_the_memory_is_not_given_back_in_its_place() {
    // 40 for the path taken, 1 because `give_back` kept the lease and the part.
    assert_eq!(runs(PART), Some(41));
}

#[test]
fn a_lease_is_neither_dropped_nor_made_up() {
    refused(
        "#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, memory)\n    span: dissolve(memory)\n    0\n",
        "source-check-unconsumed",
    );
    refused(
        "#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, memory)\n    finish(Lease(address: 4096, length: 16), memory)\n",
        "source-check-privacy",
    );
}

const HALVES: &str = "\
core.memory use Halves
core.os.macho use Byte

put(bytes mut [Byte; 8], value Byte):
    bytes.[7] :: value
    return

#entry
start() in 0 to 255:
    reserve(16) is Reserved(lease, memory)
    when memory.length < 16 return finish(lease, memory) + 100
    memory.split(8) is Halves(front, back)
    left: front
    right: back
    put(left.bytes, 40)
    when right.length = 8
        right.bytes.[right.length - 1] :: 2
    seen: left.bytes.[7] + when right.length = 8 then right.bytes.[7] else 0
    kept: settle(lease, left, right)
    when seen <= 100 then seen + kept else 102
";

#[test]
fn a_region_is_cut_in_two_and_the_bytes_of_both_are_written() {
    assert_eq!(runs(HALVES), Some(42));
}

#[test]
fn a_region_keeps_its_bytes_while_they_are_lent_and_is_given_back() {
    let start = "core.os.macho use Byte\n\nset(b mut [Byte; 1]):\n    b.[0] :: 1\n    return\n\n#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, block: memory)\n    memory: block\n    when memory.length < 16 return finish(lease, memory)\n";
    for (rest, code) in [
        (
            "    low mut [Byte; 1]: memory.bytes.[0; 1]\n    high mut [Byte; 1]: memory.bytes.[0; 1]\n    set(low)\n    set(high)\n    finish(lease, memory)\n",
            "source-check-borrow-conflict",
        ),
        (
            "    low mut [Byte; 1]: memory.bytes.[0; 1]\n    kept: finish(lease, memory)\n    set(low)\n    kept\n",
            "source-check-borrow-conflict",
        ),
        (
            "    memory.bytes.[16] :: 1\n    finish(lease, memory)\n",
            "source-check-unproved",
        ),
        ("    leak(lease)\n    0\n", "source-check-unconsumed"),
    ] {
        refused(&format!("{start}{rest}"), code);
    }
}

/// The region is as long as was asked for, or empty when the operating system gave nothing.
#[test]
fn a_region_is_only_what_the_system_granted() {
    let main = "\
longer(bytes in 0 to 18446744073709551615) in 0 to 1:
    reserve(bytes) is Reserved(lease, memory)
    long: when memory.length = bytes then 1 else 0
    kept: finish(lease, memory)
    when kept = 0 then long else 0

#entry
start() in 0 to 255: longer(16384) * 4 + longer(0) * 2 + longer(18446744073709551615)
";
    assert_eq!(runs(main), Some(6));
}

#[test]
fn a_grant_is_not_made_up() {
    refused(
        "core.memory use Granted, accept\n\n#entry\nstart() in 0 to 255:\n    span: dissolve(accept(Granted(address: 4096), 16))\n    0\n",
        "source-check-privacy",
    );
}
