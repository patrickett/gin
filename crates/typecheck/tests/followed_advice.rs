//! What an error says to do works: each program here is refused with the advice beside it, and is
//! accepted once the advice is followed.
use typecheck::{Limits, SourceCheckFailure, check_module_diagnostic};

/// The refused program, the advice it is given, and the program with the advice followed.
const FOLLOWED: &[(&str, &str, &str)] = &[
    (
        "f() in 0 to 9:
    n in 0 to 9
    n
",
        "write one after its type, as in `n in 0 to 9: 5`",
        "f() in 0 to 9:
    n in 0 to 9: 5
    n
",
    ),
    (
        "five() in 0 to 9: 5
#entry
",
        "put `#entry` on the line before a function",
        "#entry
five() in 0 to 9: 5
",
    ),
    (
        "#unrestricted
S is .A or .B or .C
f(s S) in 0 to 1: when s is
    .A then 1
",
        "add `.B then ...` and `.C then ...`, or end with `else`",
        "#unrestricted
S is .A or .B or .C
f(s S) in 0 to 1: when s is
    .A then 1
    .B then 0
    .C then 0
",
    ),
    (
        "#unrestricted
S is 'on' or 'off'
f(s S) in 0 to 1: when s is
    'on' then 1
",
        "add `'off' then ...`, or end with `else`",
        "#unrestricted
S is 'on' or 'off'
f(s S) in 0 to 1: when s is
    'on' then 1
    'off' then 0
",
    ),
    (
        "#unrestricted
Digit is in 0 to 9

#unrestricted
Slot is .Empty or .Full(Digit)
f(s Slot) in 0 to 1: when s is
    .Empty then 1
",
        "add `.Full(value) then ...`, or end with `else`",
        "#unrestricted
Digit is in 0 to 9

#unrestricted
Slot is .Empty or .Full(Digit)
f(s Slot) in 0 to 1: when s is
    .Empty then 1
    .Full(value) then 0
",
    ),
    (
        "#unrestricted
Digit is in 0 to 9

#unrestricted
Slot is .Empty or .Pair(left Digit, right Digit)
f(s Slot) in 0 to 1: when s is
    .Empty then 1
",
        "add `.Pair(left, right) then ...`, or end with `else`",
        "#unrestricted
Digit is in 0 to 9

#unrestricted
Slot is .Empty or .Pair(left Digit, right Digit)
f(s Slot) in 0 to 1: when s is
    .Empty then 1
    .Pair(left, right) then 0
",
    ),
    (
        "#unrestricted
Point has x in 0 to 9

#unrestricted
Maybe(x) is x or .None
f(s Maybe(Point)) in 0 to 9: when s is
    .None then 1
",
        "add `Point(x) then ...`, or end with `else`",
        "#unrestricted
Point has x in 0 to 9

#unrestricted
Maybe(x) is x or .None
f(s Maybe(Point)) in 0 to 9: when s is
    .None then 1
    Point(x) then x
",
    ),
    (
        "f(x in 0 to 5):
  x :: 1
",
        "a parameter can be changed when it is `mut`",
        "f(x mut in 0 to 5):
  x :: 1
",
    ),
    (
        "f(n in 0 to 9) r in 0 to 9 where r = 9: return n
",
        "add `where n = 9` to the parameter `n`, or promise less",
        "f(n in 0 to 9 where n = 9) r in 0 to 9 where r = 9: return n
",
    ),
    (
        "f() in 0 to 5:
  n in 0 to 5 := 1
  n :: 2
  n
",
        "bind it with `:` to change it later, as in `n: ...`",
        "f() in 0 to 5:
  n in 0 to 5: 1
  n :: 2
  n
",
    ),
    (
        "run(x in 0 to 9) in 1 to 2:
    when x return 2
    return 1
",
        "compare it with a number, as in `x > 0`",
        "run(x in 0 to 9) in 1 to 2:
    when x > 0 return 2
    return 1
",
    ),
    (
        "P has x in 0
",
        "write its two ends, as in `in 0 to 9`",
        "#unrestricted
P has x in 0 to 9
",
    ),
    (
        "f(n in 0 to 3) in 1 to 2: when n is
    0 then 1
    else 2
",
        "compare the number instead, as in `when n = 0 then 1 else 2`",
        "f(n in 0 to 3) in 1 to 2: when n = 0 then 1 else 2
",
    ),
    (
        "#unrestricted
N is in 0 to 1
f(n N) in 1 to 2: when n is
    0 then 1
    1 then 2
",
        "compare the number instead, as in `when n = 0 then 1 else 2`",
        "#unrestricted
N is in 0 to 1
f(n N) in 1 to 2: when n = 0 then 1 else 2
",
    ),
    (
        "cap := 1024
#unrestricted
Off is in 0 to cap
read(a Off where a < 10) in 0 to 9:
    n ref domain of Off: a
    return n
",
        "write `n ref domain of Off := a` for the loan, or `n in domain of Off: a` for a copy",
        "cap := 1024
#unrestricted
Off is in 0 to cap
read(a Off where a < 10) in 0 to 9:
    n in domain of Off: a
    return n
",
    ),
    (
        "cap := 1024
#unrestricted
Off is in 0 to cap
read(a Off where a < 10) in 0 to 9:
    n ref domain of Off: a
    return n
",
        "write `n ref domain of Off := a` for the loan, or `n in domain of Off: a` for a copy",
        "cap := 1024
#unrestricted
Off is in 0 to cap
read(a Off where a < 10) in 0 to 9:
    n ref domain of Off := a
    return n
",
    ),
    (
        "B has x
",
        "write one after its name, as in `x in 0 to 9`",
        "#unrestricted
B has x in 0 to 9
",
    ),
    (
        "Numeric has
    #infix('+')
    add(self, )
",
        "write it with two parameters, as in `add(self, other Self)`",
        "Numeric has
    #infix('+')
    add(self, other Self) Self
",
    ),
    (
        "5
",
        "give the value a name, as in `name := value`, or move it into a function",
        "name := 5
",
    ),
    (
        "T is isA or .B
",
        "to declare a case, write `.IsA`",
        "T is .IsA or .B
",
    ),
    (
        "T is A or .B
",
        "to declare a case, write `.A`",
        "T is .A or .B
",
    ),
    (
        "#unrestricted
N is in 0 to 9
Loop is .Empty or Next(N)
",
        "to declare a case that carries a value, write `.Next(...)`",
        "#unrestricted
N is in 0 to 9
Loop is .Empty or .Next(N)
",
    ),
    (
        "#unrestricted
Failure is .Memory or .Files
Res has n in 0 to 9
Outcome is .Value(Res) or .Flaw(Failure)
f(r Outcome) in 0 to 2: when r is
    .Value(...) then 0
    .Flaw(.Memory) then 1
    .Flaw(.Files) then 2
",
        "give it a name in the pattern, and end or move it",
        "#unrestricted
Failure is .Memory or .Files
Res has n in 0 to 9
Outcome is .Value(Res) or .Flaw(Failure)
f(r Outcome) in 0 to 9: when r is
    .Value(held) then end(held)
    .Flaw(.Memory) then 1
    .Flaw(.Files) then 2
end(held Res) in 0 to 9:
    held is Res(n)
    n
",
    ),
    (
        "f(n in 0 to 9) in 0 to 9: n / 0
",
        "divide by another number",
        "f(n in 0 to 9) in 0 to 9: n / 3
",
    ),
    (
        "f(n in 0 to 9, divisor in 0 to 9) in 0 to 9: n / divisor
",
        "test it first, as in `when divisor > 0`",
        "f(n in 0 to 9, divisor in 0 to 9) in 0 to 9: when divisor > 0 then n / divisor else 0
",
    ),
    (
        "f() in 0 to 255: 3 << 300
",
        "shift it by 0 to 255",
        "f() in 0 to 255: 3 << 2
",
    ),
    (
        "#unrestricted
Page is in 0 to 4096 and self % 1024 = 0
ok(n in 0 to 4096) Page: return n as Page
",
        "test it first, or take a number that already has this claim",
        "#unrestricted
Page is in 0 to 4096 and self % 1024 = 0
ok(n in 0 to 4096) Page: when n % 1024 = 0 then n as Page else 0 as Page
",
    ),
    (
        "#unrestricted
Page is in 0 and 9
",
        "write it as in `self > 0` or `self % 4 = 0`",
        "#unrestricted
Page is in 0 to 9 and self > 0
",
    ),
    (
        "Cell has n in 0 to 9
take(c Cell) in 0 to 9:
    c is Cell(n, n)
    n
",
        "give each field a name of its own",
        "Cell has n in 0 to 9
take(c Cell) in 0 to 9:
    c is Cell(n)
    n
",
    ),
    (
        "P has
  x in 0 to 9
  y in 0 to 9
f() in 2 to 2:
  whole: P(x: 1, y: 2)
  whole is P(p, y)
  return y
",
        "fields are taken by name, so write `p: field` to rename one",
        "P has
  x in 0 to 9
  y in 0 to 9
f() in 2 to 2:
  whole: P(x: 1, y: 2)
  whole is P(p: x, y)
  return y
",
    ),
    (
        "Box(element) has
    value element
    read(self) element:
        return self.value
",
        "take the record apart with `is` to move it out, or lend it to a call",
        "Box(element) has
    value element
    read(self) element:
        self is Box(value)
        return value
",
    ),
    (
        "reset(x in 0 to 9) where x :: 0:
  x :: 0
",
        "take `x` as `mut`",
        "reset(x mut in 0 to 9) where x :: 0:
  x :: 0
",
    ),
    (
        "label(): 'x'
a() in 0 to 9: return when label() is
    'y' then 2
",
        "end with an `else` arm",
        "label(): 'x'
a() in 0 to 9: return when label() is
    'y' then 2
    else 1
",
    ),
    (
        "f(value: -2) in 0 to 9: 1
",
        "remove it, and give the value in each call",
        "f(value in 0 to 9) in 0 to 9: 1
g() in 0 to 9: f(2)
",
    ),
    (
        "x: 1
",
        "write the type of the result after the parameters",
        "x in 0 to 9: 1
",
    ),
    (
        "f() in 0 to 9: x
x: #todo
",
        "bind it to a name with a type, as in `x Name: #todo`",
        "f() in 0 to 9: x
x in 0 to 9: #todo
",
    ),
    (
        "bump(n mut in 0 to 20):
  when n < 20
    return
    n :: n + 1
  return
",
        "remove it, or move the `return` to the end",
        "bump(n mut in 0 to 20):
  when n < 20
    return
  return
",
    ),
    (
        "main() in 0 to 9:
    values: [1, 2]
    values.[0] +: 1
    values.[0]
",
        "write it out, as in `values.[0] :: values.[0] + 1`",
        "#unrestricted
Byte is in 0 to 9
main() Byte:
    values [Byte; 2]: [1, 2]
    values.[0] :: values.[0] + 1
    values.[0]
",
    ),
    (
        "#unrestricted
T is .A or .B
g() T: T ()
",
        "write the case, as in `.Case(...)`",
        "#unrestricted
T is .A or .B
g() T: .A
",
    ),
    (
        "#unrestricted
Color is .Red or .Blue
f() Color: Color.Red()
",
        "write it without the parentheses",
        "#unrestricted
Color is .Red or .Blue
f() Color: Color.Red
",
    ),
    (
        "#unrestricted
Cell has left in 0 to 255
peek(cells ref [Cell; 1]) ref Cell:
    cells.[0]
read(cells ref [Cell; 1]) in 0 to 255:
    cell: peek(cells)
    cell.left
",
        "write `cell := peek(cells)` for the loan, or give `cell` its type without `ref` for a copy",
        "#unrestricted
Cell has left in 0 to 255
peek(cells ref [Cell; 1]) ref Cell:
    cells.[0]
read(cells ref [Cell; 1]) in 0 to 255:
    cell := peek(cells)
    cell.left
",
    ),
];

fn check(text: &str) -> Result<(), SourceCheckFailure> {
    let file = parser::parse_strict(text).unwrap_or_else(|error| panic!("{text}\n{error:?}"));
    check_module_diagnostic("advice", &file, &[], Limits::default()).map(drop)
}

#[test]
fn a_program_that_follows_the_advice_is_accepted() {
    for (refused, advice, followed) in FOLLOWED {
        let failure = check(refused).expect_err(refused);
        let explanation = failure.explanation.expect(refused);
        let expected = diagnostic::Support::Fix((*advice).to_owned());
        assert_eq!(explanation.support, expected, "{refused}");
        if let Err(failure) = check(followed) {
            panic!("{followed}\n{failure:?}");
        }
    }
}
