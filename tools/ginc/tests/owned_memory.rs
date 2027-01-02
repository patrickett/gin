//! Memory a record owns, `bytes [Byte; length]`: a cast makes room for values of it and bytes of
//! the room again, and the type says at every moment what the memory holds. Nothing here is marked
//! `#unchecked`.
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

use std::path::Path;
use std::process::{Command, Output};

const PRELUDE: &str = "\
core.memory use Address, Region
core.os.macho use Byte
core.os.memory use Reserved, leak, reserve

#unrestricted
Wide is in 0 to 18446744073709551615

Token has
    n in 0 to 9
    end(self) in 0 to 9:
        self is Token(n)
        n

Mem has
    length Address
    bytes [Byte; length]

One has
    length Address where length = 1
    bytes [Byte; length]

Two has
    length Address where length = 2
    bytes [Byte; length]

Eight has
    length Address where length = 8
    bytes [Byte; length]

Held has
    count in 1 to 1
    place [Token; count]

Pair has
    count in 2 to 2
    place [Token; count]

Both has
    first  Mem
    second Mem

";

fn build(main: &str) -> (tempfile::TempDir, Output) {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let core = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core");
    std::os::unix::fs::symlink(core.canonicalize().unwrap(), root.join("core")).unwrap();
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
        .output()
        .unwrap();
    (directory, output)
}

fn refused(main: &str, code: &str) {
    let main = format!("{main}\n#entry\nstart() in 0 to 255: 0\n");
    let (_directory, output) = build(&main);
    let messages = String::from_utf8_lossy(&output.stderr).into_owned()
        + &String::from_utf8_lossy(&output.stdout);
    assert!(!output.status.success(), "{main}\n{messages}");
    assert!(messages.contains(code), "{main}\n{messages}");
}

/// Two values in one piece of memory, and a number of eight bytes at an odd address.
#[test]
fn room_is_filled_emptied_and_filled_with_something_else() {
    let (directory, output) = build(
        "\
twice(room Two) in 0 to 18:
    room is Two(length, bytes)
    place: bytes as [Token; 2]
    place.[1] :: Token(n: 3)
    place.[0] :: Token(n: 4)
    first: place.[0]
    place.[0] :: Token(n: 9)
    second: place.[1]
    third: place.[0]
    back: place as [Byte; 2]
    first.end + second.end + third.end - 4

odd(room Eight) Wide:
    room is Eight(length, bytes)
    place: bytes as [Wide; 1]
    place.[0] :: 30
    place.[0]

#entry
start() in 0 to 255:
    reserve(16) is Reserved(lease, memory)
    leak(lease)
    memory is Region(length, bytes)
    return when length < 11 then 0 else
        two: Two(length: 2, bytes: bytes.[0; 2])
        gap: Mem(length: 1, bytes: bytes.[2; 1])
        gap is Mem(skipped: length, lost: bytes)
        eight: Eight(length: 8, bytes: bytes.[3; 8])
        sum: twice(two)
        when odd(eight) = 30 then sum + 30 else sum
",
    );
    assert!(output.status.success(), "{output:?}");
    let program = directory.path().join("program");
    assert_eq!(Command::new(program).status().unwrap().code(), Some(42));
}

#[test]
fn room_holds_nothing_until_it_is_given_a_value() {
    for read in ["place.[0]", "place.[i]"] {
        refused(
            &format!(
                "bad(room Eight, i in 0 to 0) Wide:\n    room is Eight(length, bytes)\n    place: bytes as [Wide; 1]\n    {read}\n"
            ),
            "use-after-move",
        );
    }
    refused(
        "bad(room One) Held:\n    room is One(length, bytes)\n    place: bytes as [Token; 1]\n    Held(count: 1, place: place)\n",
        "use-after-move",
    );
    refused(
        "bad(room Two) Pair:\n    room is Two(length, bytes)\n    place: bytes as [Token; 2]\n    place.[1] :: Token(n: 1)\n    Pair(count: 2, place: place)\n",
        "use-after-move",
    );
}

#[test]
fn a_stored_value_is_taken_once_and_never_lost() {
    refused(
        "bad(held Held) in 0 to 18:\n    held is Held(count, place)\n    first: place.[0]\n    second: place.[0]\n    back: place as [Byte; 1]\n    first.end + second.end\n",
        "use-after-move",
    );
    refused(
        "bad(held Held) Held:\n    held is Held(count, kept: place)\n    place: kept\n    place.[0] :: Token(n: 1)\n    Held(count: 1, place: place)\n",
        "overwrite-linear",
    );
    refused(
        "bad(held Held) in 0 to 0:\n    held is Held(count, place)\n    back: place as [Byte; 1]\n    0\n",
        "overwrite-linear",
    );
    refused(
        "bad(room One) in 0 to 0:\n    room is One(length, bytes)\n    place: bytes as [Token; 1]\n    place.[0] :: Token(n: 1)\n    0\n",
        "unconsumed",
    );
}

#[test]
fn room_is_exactly_as_long_as_what_it_is_for() {
    refused(
        "bad(room One) in 0 to 0:\n    room is One(length, bytes)\n    place: bytes as [Wide; 1]\n    0\n",
        "length-not-shown",
    );
    refused(
        "bad(room Mem) in 0 to 0:\n    room is Mem(length, bytes)\n    place: bytes as [Token; 1]\n    0\n",
        "length-not-shown",
    );
    refused(
        "bad(element Type, room One, value element) in 0 to 0:\n    room is One(length, bytes)\n    place: bytes as [element; 1]\n    place.[0] :: value\n    0\n",
        "length-not-shown",
    );
}

/// Memory that is only lent, or that is on the stack, is nobody's to give away.
#[test]
fn only_memory_that_is_owned_changes_what_it_holds() {
    refused(
        "Lent has\n    length Address where length = 1\n    bytes mut [Byte; length]\n\nbad(lent Lent) Held:\n    lent is Lent(length, bytes)\n    place: bytes as [Token; 1]\n    place.[0] :: Token(n: 1)\n    Held(count: 1, place: place)\n",
        "type-mismatch",
    );
    refused(
        "Lent has\n    length Address\n    bytes mut [Byte; length]\n\nsame(element Type, value element) element: value\n\nbad(lent Lent) Mem:\n    lent is Lent(length, bytes)\n    Mem(length: length, bytes: same(bytes))\n",
        "invalid-memory-view",
    );
    refused(
        "bad(room mut One) One: One(length: 1, bytes: room.bytes)\n",
        "flaw",
    );
    for given in ["here", "here.[0; 8]"] {
        refused(
            &format!(
                "bad() Mem:\n    here [Byte; 8]: [7; 8]\n    Mem(length: 8, bytes: {given})\n"
            ),
            "flaw",
        );
    }
    refused(
        "bad(at Address) Mem: Mem(length: 8, bytes: at as [Byte; 8])\n",
        "needs-unchecked",
    );
}

#[test]
fn memory_does_not_change_while_it_is_lent() {
    refused(
        "bad(room One) in 0 to 9:\n    room is One(length, kept: bytes)\n    bytes: kept\n    lent mut [Byte; 1]: bytes.[0; 1]\n    place: bytes as [Token; 1]\n    place.[0] :: Token(n: 1)\n    lent.[0] :: 200\n    value: place.[0]\n    back: place as [Byte; 1]\n    value.end\n",
        "borrow-conflict",
    );
}

#[test]
fn the_parts_of_memory_share_no_byte() {
    refused(
        "bad(room Two) Both:\n    room is Two(length, bytes)\n    Both(first: Mem(length: 2, bytes: bytes.[0; 2]), second: Mem(length: 1, bytes: bytes.[1; 1]))\n",
        "index-may-be-outside",
    );
    for after in ["bytes", "bytes.[0; 2]"] {
        refused(
            &format!(
                "bad(room Two) Both:\n    room is Two(length, bytes)\n    first: Mem(length: 1, bytes: bytes.[0; 1])\n    Both(first: first, second: Mem(length: 2, bytes: {after}))\n"
            ),
            "flaw",
        );
    }
    refused(
        "bad(room Two) Mem:\n    room is Two(length, bytes)\n    Mem(length: 3, bytes: bytes.[0; 3])\n",
        "index-may-be-outside",
    );
}

/// What a stored value borrows is seen by nobody, whether or not its type is a parameter.
#[test]
fn memory_keeps_no_borrow() {
    for keeps in [
        "Keep has\n    count in 1 to 1\n    place [Lent; count]\n",
        "Keep(element) has\n    count in 1 to 1\n    place [element; count]\n\npass(keep Keep(Lent)) Keep(Lent): keep\n",
    ] {
        refused(
            &format!("Lent has\n    at mut Wide\n\n{keeps}"),
            "borrow-escape",
        );
    }
}

/// Pieces are joined only where the second is proved to start at the end of the first, and only
/// once each.
#[test]
fn only_pieces_that_touch_are_joined() {
    let join = |test: &str, pieces: &str, length: &str| {
        format!(
            "bad(front Mem, back Mem) Mem:\n    front is Mem(length, bytes)\n    back is Mem(more: length, rest: bytes)\n    start: bytes as Address\n    next: rest as Address\n    when {test} and length + more <= Address.max\n        return Mem(length: {length}, bytes: {pieces} as [Byte; {length}])\n    Mem(length: length, bytes: bytes)\n"
        )
    };
    let touch = "start + length = next";
    let accepted = format!(
        "{}\n#entry\nstart() in 0 to 255: 0\n",
        join(touch, "(bytes, rest)", "length + more")
    );
    let (_directory, output) = build(&accepted);
    assert!(output.status.success(), "{output:?}");
    for (test, pieces, length, code) in [
        (
            "start < next",
            "(bytes, rest)",
            "length + more",
            "length-not-shown",
        ),
        (
            "start + length <= next",
            "(bytes, rest)",
            "length + more",
            "length-not-shown",
        ),
        (touch, "(rest, bytes)", "length + more", "length-not-shown"),
        (touch, "(bytes, rest)", "more", "length-not-shown"),
        (touch, "(bytes, bytes)", "length + more", "use-after-move"),
    ] {
        refused(&join(test, pieces, length), code);
    }
    refused(
        "bad(front Mem, back One) Byte:\n    front is Mem(length, bytes)\n    back is One(more: length, rest: bytes)\n    start: bytes as Address\n    next: rest as Address\n    when start + length = next and length + more <= Address.max\n        all: (bytes, rest) as [Byte; length + more]\n        return rest.[0]\n    0\n",
        "use-after-move",
    );
    refused(
        "Lent has\n    length Address\n    bytes mut [Byte; length]\n\nbad(front Lent, back Mem) Mem:\n    front is Lent(length, bytes)\n    back is Mem(more: length, rest: bytes)\n    start: bytes as Address\n    next: rest as Address\n    when start + length = next and length + more <= Address.max\n        return Mem(length: length + more, bytes: (bytes, rest) as [Byte; length + more])\n    Mem(length: more, bytes: rest)\n",
        "invalid-memory-view",
    );
}

/// The address of a piece says nothing of the one its name is given later.
#[test]
fn an_address_is_of_the_memory_and_not_of_its_name() {
    refused(
        "bad(front Mem, other Mem, back Mem) Both:\n    front is Mem(length, kept: bytes)\n    other is Mem(length2: length, far: bytes)\n    back is Mem(more: length, rest: bytes)\n    bytes: kept\n    start: bytes as Address\n    next: rest as Address\n    when start + length = next and length2 = length and length + more <= Address.max\n        gone: Mem(length: length, bytes: bytes)\n        bytes :: far\n        return Both(first: gone, second: Mem(length: length + more, bytes: (bytes, rest) as [Byte; length + more]))\n    Both(first: Mem(length: length, bytes: bytes), second: Mem(length: more, bytes: rest))\n",
        "length-not-shown",
    );
}

/// Two bytes cut apart and joined again hold two values, one on each side of the cut.
#[test]
fn joined_memory_is_used_across_the_seam() {
    let (directory, output) = build(
        "\
mend(front One, back One) in 0 to 18:
    front is One(length, bytes)
    back is One(more: length, rest: bytes)
    start: bytes as Address
    next: rest as Address
    return when start + length = next then whole(Two(length: 2, bytes: (bytes, rest) as [Byte; 2])) else 0

whole(room Two) in 0 to 18:
    room is Two(length, bytes)
    place: bytes as [Token; 2]
    place.[0] :: Token(n: 8)
    place.[1] :: Token(n: 5)
    first: place.[0]
    second: place.[1]
    first.end + second.end

#entry
start() in 0 to 255:
    reserve(16) is Reserved(lease, memory)
    leak(lease)
    memory is Region(length, bytes)
    return when length < 2 then 0 else
        front: One(length: 1, bytes: bytes.[0; 1])
        back: One(length: 1, bytes: bytes.[1; 1])
        mend(front, back)
",
    );
    assert!(output.status.success(), "{output:?}");
    let program = directory.path().join("program");
    assert_eq!(Command::new(program).status().unwrap().code(), Some(13));
}

const LENT: &str = "\
peek(token ref Token) ref Token: token

first(byte ref Byte) ref Byte: byte

pick(at in 0 to 1) in 0 to 1: at

";

/// A value in memory is read where it is, and the memory still owes it.
#[test]
fn a_value_in_memory_is_read_in_place() {
    let (directory, output) = build(&format!(
        "{LENT}\
inside(pair ref Pair, i in 0 to 1) in 0 to 99: pair.place.[i].n * 10 + peek(pair.place.[0]).n

#entry
start() in 0 to 255:
    reserve(16) is Reserved(lease, memory)
    leak(lease)
    memory is Region(length, bytes)
    return when length < 2 then 0 else
        part: bytes.[0; 2]
        place: part as [Token; 2]
        place.[0] :: Token(n: 3)
        place.[1] :: Token(n: 4)
        kept ref Token := peek(place.[pick(1)])
        seen: place.[0].n * 10 + kept.n
        pair: Pair(count: 2, place: place)
        sum: seen + inside(pair, 1)
        pair is Pair(count, rest: place)
        sum + rest.[0].end + rest.[1].end
"
    ));
    assert!(output.status.success(), "{output:?}");
    let program = directory.path().join("program");
    assert_eq!(Command::new(program).status().unwrap().code(), Some(84));
}

/// Memory keeps what it holds, and its bytes stay bytes, while a borrow of an element is used.
#[test]
fn a_borrow_of_an_element_holds_the_memory() {
    let room = "    room is Two(length, bytes)\n    byte ref Byte := first(bytes.[0])\n";
    for after in [
        "    place: bytes as [Token; 2]\n    byte\n",
        "    part: bytes.[0; 1]\n    byte\n",
        "    part: bytes.[0; 2]\n    byte\n",
    ] {
        refused(
            &format!("{LENT}bad(room Two) in 0 to 255:\n{room}{after}"),
            "borrow-conflict",
        );
    }
    refused(
        &format!(
            "{LENT}bad(front One, back One) in 0 to 255:\n    front is One(length, bytes)\n    back is One(more: length, rest: bytes)\n    byte ref Byte := first(bytes.[0])\n    start: bytes as Address\n    next: rest as Address\n    when start + length = next\n        all: (bytes, rest) as [Byte; 2]\n        return byte\n    0\n"
        ),
        "borrow-conflict",
    );
    for read in ["place.[0].n", "place.[i].n", "peek(place.[i]).n"] {
        refused(
            &format!(
                "{LENT}bad(room Two, i in 0 to 1) in 0 to 9:\n    room is Two(length, bytes)\n    place: bytes as [Token; 2]\n    {read}\n"
            ),
            "use-after-move",
        );
    }
}
