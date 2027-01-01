//! `core.memory`'s regions and slots, compiled and run: memory is a linear `Region`, room for a
//! value is cut from it, and a linear value is stored there and taken back out.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::path::Path;
use std::process::Command;

const PRELUDE: &str = "\
core.memory use Address, Apart, Carved, Empty, Full, Joined, Region, Room, Span, Taken, carve, dissolve, fill, join, release, take
core.os.memory use Lease, Reserved, Returned, give_back, leak, reserve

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
        .Kept(kept)
            kept is Reserved(held: lease, memory)
            leak(held)
            span: dissolve(memory)
            1

settle(lease Lease, left Region, right Region) in 0 to 1:
    when join(left, right) is
        .One(whole) then finish(lease, whole)
        .Two(parts)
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
        .Cut(room)
            room is Room(slot, rest)
            token_stored(lease, slot, rest)
        .Whole(rest)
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
        .Cut(room)
            room is Room(slot, rest)
            nest_stored(lease, slot, rest)
        .Whole(rest)
            kept: finish(lease, rest)
            0

too_short() in 0 to 1:
    reserve(4) is Reserved(lease, memory)
    when carve(Wide, memory) is
        .Cut(room)
            room is Room(slot, rest)
            kept: settle(lease, release(Wide, slot), rest)
            0
        .Whole(rest)
            kept: finish(lease, rest)
            1

after_one_byte(lease Lease, first Region, later Region) in 0 to 2:
    when carve(Wide, later) is
        .Cut(room)
            room is Room(slot, rest)
            span: dissolve(release(Wide, slot))
            kept: settle(lease, first, rest)
            0
        .Whole(rest)
            kept: settle(lease, first, rest)
            2

misaligned() in 0 to 2:
    reserve(16) is Reserved(lease, memory)
    when carve(Token, memory) is
        .Cut(room)
            room is Room(slot, rest)
            after_one_byte(lease, release(Token, slot), rest)
        .Whole(rest)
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
        "#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, block: memory)\n    leak(lease)\n    0\n",
        "unconsumed",
    );
    refused(
        "#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, memory)\n    return when carve(Token, memory) is\n        .Cut(room)\n            room is Room(slot, rest)\n            finish(lease, rest)\n        .Whole(rest) then finish(lease, rest)\n",
        "unconsumed",
    );
}

#[test]
fn memory_is_given_back_once() {
    refused(
        "#entry\nstart() in 0 to 255:\n    reserve(16) is Reserved(lease, block: memory)\n    leak(lease)\n    first: dissolve(block)\n    second: dissolve(block)\n    0\n",
        "use-after-move",
    );
}

#[test]
fn a_region_and_a_slot_are_not_built_from_a_number_outside_the_library() {
    refused(
        "#entry\nstart() in 0 to 255:\n    span: dissolve(Region(length: 8, bytes: 12345))\n    0\n",
        "type-mismatch",
    );
    refused(
        "put(value Token) Full(Token): fill(Token, Empty(address: 12345), value)\n",
        "private-name",
    );
    refused(
        "put(value Token) Full(Token): fill(Token, 12345, value)\n",
        "type-mismatch",
    );
}

#[test]
fn a_slot_is_filled_when_empty_and_emptied_when_full_at_its_own_type() {
    refused(
        "bad(slot Empty(Token)) Taken(Token): take(Token, slot)\n",
        "type-mismatch",
    );
    refused(
        "bad(slot Full(Token), value Token) Full(Token): fill(Token, slot, value)\n",
        "type-mismatch",
    );
    refused(
        "bad(slot Empty(Token)) Full(Wide): fill(Wide, slot, 5)\n",
        "type-mismatch",
    );
}

#[test]
fn two_views_of_one_address_are_not_held_together() {
    refused(
        "#unrestricted\nCell is in 0 to 9\n\n#unchecked\nshared(address Address) in 0 to 9:\n    first: address as mut [Cell; 1]\n    second: address as mut [Cell; 1]\n    first.[0] :: 1\n    second.[0] :: 7\n    first.[0]\n",
        "borrow-conflict",
    );
}

/// What a stored value borrows is seen by nobody: it could be gone when the value is taken out.
#[test]
fn a_value_that_borrows_is_not_stored() {
    for (field, value) in [
        ("mut Wide", "Wide: 7"),
        ("ref [Wide; 4]", "[Wide; 4]: [7; 4]"),
    ] {
        refused(
            &format!(
                "Lent has\n    at {field}\n\nhide(slot Empty(Lent)) Full(Lent):\n    local {value}\n    lent: Lent(at: local)\n    fill(Lent, slot, lent)\n"
            ),
            "borrow-escape",
        );
    }
    for hidden in [
        "Kept has\n    slot Full(Lent)\n",
        "Kept(element) has\n    slot Full(element)\n\npass(kept Kept(Lent)) Kept(Lent): kept\n",
        "Kept(element) is .Some(Full(element)) or .None\n\npass(kept Kept(Lent)) Kept(Lent): kept\n",
        "cut(region Region) Carved(Lent): carve(Lent, region)\n",
    ] {
        refused(
            &format!("Lent has\n    at mut Wide\n\n{hidden}"),
            "borrow-escape",
        );
    }
}

/// A slot holds no borrow itself, so its size is a number like that of any other record: how many
/// it holds, and where.
#[test]
fn a_slot_has_a_size() {
    let (directory, output) = build(
        "#entry\nstart() in 0 to 255:\n    size: #size(Full(Token))\n    when size <= 255 then size else 255\n",
    );
    assert!(output.status.success(), "{output:?}");
    let program = directory.path().join("program");
    assert_eq!(Command::new(&program).status().unwrap().code(), Some(16));
}
