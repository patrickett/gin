//! `core.memory`'s regions and slots, compiled and run: memory is a linear `Region`, room for a
//! value is cut from it, and a linear value is stored there and taken back out.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

#[path = "support/package.rs"]
mod support;
use std::path::Path;
use std::process::Command;

const PRELUDE: &str = "\
core.memory use Address, Apart, Carved, Empty, Full, Joined, Region, Room, Span, Taken, carve, dissolve, fill, join, region, release, take
os.memory use Lease, Reserved, Returned, give_back, leak, reserve

#unrestricted
Wide is in 0 to 18446744073709551615

Token has
    n in 0 to 9
    end(self) in 0 to 9:
        self is Token(n)
        n

Pair has
    a in 0 to 9
    b in 0 to 65535
    end(self) in 0 to 99:
        self is Pair(a, b)
        when b <= 90 then a + b else 99

Nest has
    tag in 0 to 9
    pair Pair
    last in 0 to 9
    end(self) in 0 to 117:
        self is Nest(tag, pair, last)
        tag + pair.end + last

finish(lease Lease, block Region) in 0 to 1:
    when give_back(lease, block) is
        .Done then 0
        .Kept(kept) then
            kept is Reserved(held, memory)
            leak(held)
            span: dissolve(memory)
            1

settle(lease Lease, left Region, right Region) in 0 to 1:
    when join(left, right) is
        .One(whole) then finish(lease, whole)
        .Two(parts) then
            parts is Apart(first, second)
            span: dissolve(second)
            finish(lease, first)

";

const MAIN: &str = "\
token_stored(lease Lease, empty Empty(Token), rest Region) in 0 to 9:
    full: fill(Token, empty, Token(n: 7))
    take(Token, full) is Taken(value, slot)
    kept: settle(lease, release(Token, slot), rest)
    value.end

token_trip() in 0 to 9:
    reserve(16) is Reserved(lease, memory)
    when carve(Token, memory) is
        .Cut(room) then
            room is Room(slot, rest)
            token_stored(lease, slot, rest)
        .Whole(rest) then
            kept: finish(lease, rest)
            0

nest_stored(lease Lease, empty Empty(Nest), rest Region) in 0 to 117:
    full: fill(Nest, empty, Nest(tag: 1, pair: Pair(a: 2, b: 30), last: 4))
    take(Nest, full) is Taken(value, slot)
    kept: settle(lease, release(Nest, slot), rest)
    value.end

nest_trip() in 0 to 117:
    reserve(16) is Reserved(lease, memory)
    when carve(Nest, memory) is
        .Cut(room) then
            room is Room(slot, rest)
            nest_stored(lease, slot, rest)
        .Whole(rest) then
            kept: finish(lease, rest)
            0

too_short() in 0 to 1:
    reserve(4) is Reserved(lease, memory)
    when carve(Wide, memory) is
        .Cut(room) then
            room is Room(slot, rest)
            kept: settle(lease, release(Wide, slot), rest)
            0
        .Whole(rest) then
            kept: finish(lease, rest)
            1

after_one_byte(lease Lease, first Region, later Region) in 0 to 2:
    when carve(Wide, later) is
        .Cut(room) then
            room is Room(slot, rest)
            span: dissolve(release(Wide, slot))
            kept: settle(lease, first, rest)
            0
        .Whole(rest) then
            kept: settle(lease, first, rest)
            2

misaligned() in 0 to 2:
    reserve(16) is Reserved(lease, memory)
    when carve(Token, memory) is
        .Cut(room) then
            room is Room(slot, rest)
            after_one_byte(lease, release(Token, slot), rest)
        .Whole(rest) then
            kept: finish(lease, rest)
            0

#entry
start() in 0 to 255:
    first: token_trip()
    second: nest_trip()
    third: too_short()
    fourth: misaligned()
    total: first + second + third + fourth
    when total <= 255 then total else 255
";

fn lay_out(root: &Path, main: &str) {
    for package in ["core", "os"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(package);
        std::os::unix::fs::symlink(source.canonicalize().unwrap(), root.join(package)).unwrap();
    }
    std::fs::write(
        root.join("main.gin"),
        support::entered("app", &format!("{PRELUDE}{main}")),
    )
    .unwrap();
    std::fs::write(
        root.join("mod.flask"),
        "#settings\nmodule: \"app\"\nversion: 0.1.0\ntarget: \"aarch64-apple-darwin\"\n\n#dependencies\ncore: \"./core\"\nos: \"./os\"\n",
    )
    .unwrap();
}

fn build(main: &str) -> (tempfile::TempDir, std::process::Output) {
    let directory = tempfile::tempdir().unwrap();
    lay_out(directory.path(), main);
    let output = Command::new(env!("CARGO_BIN_EXE_ginc"))
        .args(["--emit", "exe", "--output"])
        .arg(directory.path().join("program"))
        .arg(directory.path())
        .env_remove("GIN_PROFILE_JSON")
        .env_remove("GINC_TIMINGS")
        .env_remove("GINC_FAST_LLVM")
        .output()
        .unwrap();
    (directory, output)
}

#[test]
fn linear_records_are_stored_in_room_cut_from_a_region_and_taken_back() {
    let (directory, output) = build(MAIN);
    assert!(output.status.success(), "{output:?}");
    // 7 from the one-field record, 1 + 2 + 30 + 4 from the record holding a record, 1 from a
    // region too short for the element, 2 from a region whose address is not aligned for it.
    let program = directory.path().join("program");
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(47));
}

fn refused(main: &str, code: &str) {
    let (_directory, output) = build(main);
    assert!(!output.status.success(), "{main}");
    let messages = String::from_utf8_lossy(&output.stderr).into_owned()
        + &String::from_utf8_lossy(&output.stdout);
    assert!(messages.contains(code), "{main}\n{messages}");
}

#[test]
fn memory_that_is_not_given_back_is_refused() {
    refused(
        "#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, block)\n    leak(lease)\n    0\n",
        "source-check-unconsumed",
    );
    refused(
        "#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, memory)\n    return when carve(Token, memory) is\n        .Cut(room) then\n            room is Room(slot, rest)\n            finish(lease, rest)\n        .Whole(rest) then finish(lease, rest)\n",
        "source-check-unconsumed",
    );
}

#[test]
fn memory_is_given_back_once() {
    refused(
        "#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, block)\n    leak(lease)\n    first: dissolve(block)\n    second: dissolve(block)\n    0\n",
        "source-check-use-after-move",
    );
}

#[test]
fn a_region_and_a_slot_are_not_built_from_a_number_outside_the_library() {
    refused(
        "#entry\nstart() in 0 to 255:\n    span: dissolve(Region(address: 12345, length: 8))\n    0\n",
        "source-check-privacy",
    );
    refused(
        "put(value Token) Full(Token): fill(Token, Empty(address: 12345), value)\n",
        "source-check-privacy",
    );
    refused(
        "put(value Token) Full(Token): fill(Token, 12345, value)\n",
        "source-check-type",
    );
}

#[test]
fn a_region_must_be_proved_to_end_inside_the_address_space() {
    refused(
        "#unchecked\nany(address Address, length Address) Region: region(address, length)\n",
        "source-check-unproved",
    );
}

#[test]
fn a_slot_is_filled_when_empty_and_emptied_when_full_at_its_own_type() {
    refused(
        "bad(slot Empty(Token)) Taken(Token): take(Token, slot)\n",
        "source-check-type",
    );
    refused(
        "bad(slot Full(Token), value Token) Full(Token): fill(Token, slot, value)\n",
        "source-check-type",
    );
    refused(
        "bad(slot Empty(Token)) Full(Wide): fill(Wide, slot, 5)\n",
        "source-check-type",
    );
}

#[test]
fn two_views_of_one_address_are_not_held_together() {
    refused(
        "#unrestricted\nCell is in 0 to 9\n\n#unchecked\nshared(address Address) in 0 to 9:\n    first: address as mut [Cell; 1]\n    second: address as mut [Cell; 1]\n    first.[0] :: 1\n    second.[0] :: 7\n    deref first.[0]\n",
        "source-check-borrow-conflict",
    );
}
