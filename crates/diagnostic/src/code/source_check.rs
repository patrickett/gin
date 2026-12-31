use super::traits::codes;

codes! {
    /// Mistakes the source checker finds, and what it warns about.
    SourceCheckCode {
        Flaw CheckerBudgetSpent "checker-budget-spent"
            "this takes the compiler more work to check than it allows"
            "The checker does a limited amount of work for each file, so that no program can make it run forever. Split long functions into smaller ones, or move some of them to another file.";
        Flaw MalformedCode "malformed-code"
            "this is not a form the language has here"
            "The words are known, but they do not go together this way at this place. Compare it with how the same thing is written elsewhere.";
        Flaw NotSupported "not-supported"
            "the compiler does not support this here yet"
            "This may work in a later version of the compiler. The message says what to write in its place, when there is something.";
        Flaw PrivateName "private-name"
            "this is private to the module that declares it"
            "A name that starts with `_` can only be used in the module that declares it. Use what that module offers in its place.";
        Flaw UnknownName "unknown-name"
            "a name here is not in scope"
            "Nothing here has this name. Check the spelling, declare it, or import it from the module that has it. A name declared inside a block is only there until the block ends."
            wrong "double(count in 0 to 9) in 0 to 18: cuont * 2
" right "double(count in 0 to 9) in 0 to 18: count * 2
";
        Flaw UnknownType "unknown-type"
            "no type of this name is in scope"
            "A type is written here, and none of this name is declared or imported. Check the spelling, or import it from the module that has it."
            wrong "next(n Digt) in 0 to 10: n + 1
" right "next(n in 0 to 9) in 0 to 10: n + 1
";
        Flaw UnknownModule "unknown-module"
            "there is no module to import from"
            "The path before `use` names a module of this package or of one it depends on. Check the path, and that the package is a dependency.";
        Flaw UnknownField "unknown-field"
            "the type has no field of this name"
            "A record has only the fields its `has` lists. Check the spelling."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

height(p Point) in 0 to 9: p.z
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

height(p Point) in 0 to 9: p.y
";
        Flaw UnknownMethod "unknown-method"
            "the type has no function of this name"
            "A function called with a dot is declared in the `has` block of the type. Check the spelling, or declare it there."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

height(p Point) in 0 to 9: p.height()
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9
    height(self) in 0 to 9: self.y

height(p Point) in 0 to 9: p.height()
";
        Flaw UnknownCase "unknown-case"
            "the union has no case of this name"
            "A value of a union is one of the cases its type lists, and no other. Check the spelling, or add the case to the type."
            wrong "#unrestricted
Light is .Red or .Amber or .Green

start() Light: .Blue
" right "#unrestricted
Light is .Red or .Amber or .Green

start() Light: .Green
";
        Flaw AmbiguousName "ambiguous-name"
            "this name stands for two things here"
            "Give one of the two another name, so that each use can only mean one of them.";
        Flaw DeclaredTwice "declared-twice"
            "this name is already declared"
            "A name means one thing in the place it is declared in, including a parameter, a field and a case. Give one of the two another name."
            wrong "add(n in 0 to 9, n in 0 to 9) in 0 to 18: n + n
" right "add(n in 0 to 9, m in 0 to 9) in 0 to 18: n + m
";
        Flaw CircularDefinition "circular-definition"
            "this is defined in terms of itself"
            "To work this out, the compiler first needs the thing itself. Give one part of the circle a value or a type that does not lead back to it. A function that calls itself is refused too: repeat with a loop."
            wrong "width := height
height := width
" right "width := height
height := 4
";
        Flaw TypeMismatch "type-mismatch"
            "the type of this does not fit here"
            "One type is expected and the value has another. The message names both, and points at what expects it. Change the value, or what is declared for it."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

origin() Point: 0
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

origin() Point: Point(x: 0, y: 0)
";
        Flaw NumberOutOfRange "number-out-of-range"
            "this number is not shown to be in the range expected here"
            "A number type says which numbers it holds, and a value must be known to be one of them on every path. Test it first, narrow the type it comes from, or widen the type that takes it."
            wrong "next(n in 0 to 9) in 0 to 9: n + 1
" right "next(n in 0 to 9) in 0 to 10: n + 1
";
        Flaw UndeclaredResult "undeclared-result"
            "a function gives a result it does not declare"
            "A function's result has a type, written after its parameters. Write it there, or end the body with something that gives no value."
            wrong "five(): 5
" right "five() in 0 to 9: 5
";
        Flaw MissingResult "missing-result"
            "a function declares a result and gives none"
            "The last line of a body is its result. End the body with the value."
            wrong "five() in 0 to 9:
    n: 5
" right "five() in 0 to 9:
    n: 5
    n
";
        Flaw MissingBody "missing-body"
            "this needs a body"
            "Write what it does after `:`. Only a trait may declare a function without saying what it does."
            wrong "five() in 0 to 9
" right "five() in 0 to 9: 5
";
        Flaw MissingType "missing-type"
            "this needs a type"
            "Write the type after the name."
            wrong "#unrestricted
Point has x
" right "#unrestricted
Point has x in 0 to 9
";
        Flaw CannotInferType "cannot-infer-type"
            "nothing here says which type this is"
            "The compiler takes a type from what surrounds a value, and here nothing decides it, or two things disagree. Write the type where the value is bound, or in the call."
            wrong "empty() in 0 to 1:
    values := []
    1
" right "some() in 0 to 1:
    values := [1]
    values.[0]
";
        Flaw TypeContainsItself "type-contains-itself"
            "a type holds itself, so it has no size"
            "A value of this type would need room for another one inside it, without end. Hold a number that finds the other value instead, such as its place in an array."
            wrong "#unrestricted
Node has next Node
" right "#unrestricted
Node has next in 0 to 9
";
        Flaw NotAType "not-a-type"
            "a type is expected here"
            "This place takes a type or a range, and something else is written."
            wrong "let value = 1
" right "value() in 0 to 9: 1
";
        Flaw NotAValue "not-a-value"
            "a type is written where a value is expected"
            "Make a value of the type, with the fields or the case it needs."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

origin() Point: Point
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

origin() Point: Point(x: 0, y: 0)
";
        Flaw NotCallable "not-callable"
            "this is not a function or a type, so it is not called"
            "Only functions, types with fields and cases that carry a value take parentheses. Leave them out, or call something else."
            wrong "twice(n in 0 to 9) in 0 to 18: n(2)
" right "twice(n in 0 to 9) in 0 to 18: n * 2
";
        Flaw NotARecord "not-a-record"
            "only a record has fields"
            "A dot reads a field, and this type has none. Use the value itself."
            wrong "height(n in 0 to 9) in 0 to 9: n.height
" right "height(n in 0 to 9) in 0 to 9: n
";
        Flaw NotAnArray "not-an-array"
            "only an array has elements"
            "`.[...]` reads an element of an array, and this is something else. Use the value itself."
            wrong "first(n in 0 to 9) in 0 to 9: n.[0]
" right "first(n [0 to 9; 4]) in 0 to 9: n.[0]
";
        Flaw NotAUnion "not-a-union"
            "only a union has cases"
            "A case is told apart only for a type written with `or`. Compare a number instead."
            wrong "f(n in 0 to 9) in 0 to 1: when n is .Zero then 1 else 0
" right "f(n in 0 to 9) in 0 to 1: when n = 0 then 1 else 0
";
        Flaw NotAPlace "not-a-place"
            "this needs a value that is kept under a name"
            "Lending a value, or reading a part of it, needs a place where it stays. Bind it to a name first."
            wrong "first() in 0 to 9: [1, 2].[0]
" right "first() in 0 to 9:
    values := [1, 2]
    values.[0]
";
        Flaw NotAConstant "not-a-constant"
            "this must be a number known while compiling"
            "Ends of ranges, lengths of arrays and constants are worked out before the program runs. Use numbers, constants and arithmetic on them."
            wrong "f(n in 1 to 9) in 0 to 9:
    values: [0; n]
    1
" right "f() in 0 to 9:
    values: [0; 4]
    values.[1]
";
        Flaw NotACondition "not-a-condition"
            "this is not a condition"
            "A condition is a comparison, such as `count > 0`, or an `is` test. Several are joined by `and`, or by `or`, but not by both."
            wrong "f(n in 0 to 9) in 0 to 1: when n then 1 else 0
" right "f(n in 0 to 9) in 0 to 1: when n > 0 then 1 else 0
";
        Flaw MissingArm "missing-arm"
            "a `when` leaves out a value it can be given"
            "Every value the subject can have needs an arm. Add the arms that are missing, or end with `else`."
            wrong "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    .Green then 0
" right "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    .Green then 0
    .Amber then 5
";
        Flaw DuplicateArm "duplicate-arm"
            "two arms take the same value"
            "The first arm takes the value, so the second would never run. Remove one of them."
            wrong "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    .Green then 0
    .Amber then 5
    .Red then 1
" right "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    .Green then 0
    .Amber then 5
";
        Flaw ArmNeverTaken "arm-never-taken"
            "no value reaches this arm"
            "What the subject can be, or the arms before it, leave nothing for this one. Remove it."
            wrong "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    .Green then 0
    .Amber then 5
    else 1
" right "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    .Green then 0
    .Amber then 5
";
        Flaw ArmAfterElse "arm-after-else"
            "`else` is the last arm"
            "`else` takes everything left, so no arm can follow it. Move it to the end."
            wrong "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    else 0
    .Amber then 5
" right "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    .Amber then 5
    else 0
";
        Flaw ArmDoesNotFit "arm-does-not-fit"
            "this arm is not written for what is looked at"
            "An arm is written like the values it takes: a number for a number, a text for a text, a case for a union."
            wrong "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    'red' then 60
    else 0
" right "#unrestricted
Light is .Red or .Amber or .Green

wait(light Light) in 0 to 60: when light is
    .Red then 60
    else 0
";
        Flaw UnsupportedGuard "unsupported-guard"
            "a guard cannot stand on this arm"
            "A guard, the `if` of an arm, stands directly before the arm without one for the same case. Elsewhere, test it in a `when` inside the arm."
            wrong "#unrestricted
Code is in 0 to 9

#unrestricted
Outcome is .Done or .Failure(Code)

f(o Outcome) in 0 to 2: when o is
    .Failure(c) and c < 5 then 1
    .Done then 0
    .Failure(c) then 2
" right "#unrestricted
Code is in 0 to 9

#unrestricted
Outcome is .Done or .Failure(Code)

f(o Outcome) in 0 to 2: when o is
    .Done then 0
    .Failure(c) and c < 5 then 1
    .Failure(c) then 2
";
        Flaw UnsupportedPattern "unsupported-pattern"
            "this pattern goes further than an arm can"
            "An arm looks into one place at a time. Match the rest in a `when` inside the arm.";
        Flaw CaseNotShown "case-not-shown"
            "the value is not shown to be this case"
            "The value can be another case here. Test it with `is` first.";
        Flaw InvalidCase "invalid-case"
            "this is not how a case is declared"
            "A new case is written with a dot, as in `.Name` or `.Name(Type)`. A name without a dot joins a type that exists already."
            wrong "#unrestricted
Level is Low = 1 or .High = 2
" right "#unrestricted
Level is .Low = 1 or .High = 2
";
        Flaw InvalidCaseValue "invalid-case-value"
            "these cases do not all have a value of one kind"
            "The cases of a union can each stand for a number or a text, written `.Name = 1`. Either all of them do or none does, all of one kind and each different."
            wrong "#unrestricted
Level is .Low = 1 or .High = 1
" right "#unrestricted
Level is .Low = 1 or .High = 2
";
        Flaw WrongFields "wrong-fields"
            "the fields given are not those of the type"
            "A record is made by giving each field its value once, by name. The message says which are missing or not known."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

origin() Point: Point(x: 0)
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

origin() Point: Point(x: 0, y: 0)
";
        Flaw WrongArgumentCount "wrong-argument-count"
            "a function is called with the wrong number of arguments"
            "Give one argument for each parameter the function declares."
            wrong "add(a in 0 to 9, b in 0 to 9) in 0 to 18: a + b
five() in 0 to 18: add(5)
" right "add(a in 0 to 9, b in 0 to 9) in 0 to 18: a + b
five() in 0 to 18: add(5, 0)
";
        Flaw WrongTypeArguments "wrong-type-arguments"
            "a type is given the wrong type arguments"
            "A type takes exactly the arguments its declaration lists, each a type or a number as it says there."
            wrong "#unrestricted
Digit is in 0 to 9

#unrestricted
Box(item) has value item

open(b Box(Digit, Digit)) Digit: b.value
" right "#unrestricted
Digit is in 0 to 9

#unrestricted
Box(item) has value item

open(b Box(Digit)) Digit: b.value
";
        Flaw NamedArgument "named-argument"
            "an argument is given by name where none is taken"
            "A function takes its arguments in order. Write only the value."
            wrong "add(a in 0 to 9, b in 0 to 9) in 0 to 18: a + b
five() in 0 to 18: add(a: 5, b: 0)
" right "add(a in 0 to 9, b in 0 to 9) in 0 to 18: a + b
five() in 0 to 18: add(5, 0)
";
        Flaw MissingOperator "missing-operator"
            "the type does not define this operator"
            "An operator on your own type is a method of it marked `#infix`. Write one, or call a method by name."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

f(p Point) in 0 to 18: p + 1
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

f(p Point) in 0 to 18: p.x + 1
";
        Flaw InvalidOperatorMethod "invalid-operator-method"
            "this method cannot define an operator"
            "`#infix` stands on a method that takes `self` and one other value, for an operator the language has."
            wrong "#unrestricted
Point has
    x in 0 to 9
    #infix('+')
    add(self) in 0 to 9: self.x
" right "#unrestricted
Point has
    x in 0 to 9
    #infix('+')
    add(self, n in 0 to 9) in 0 to 18: self.x + n
";
        Flaw MissingSelf "missing-self"
            "a method needs `self` as its first parameter"
            "`self` is the value a method is called on. Put it first, or call the function on the type instead of a value."
            wrong "#unrestricted
Point has
    x in 0 to 9
    add(n in 0 to 9, self) in 0 to 18: self.x + n
" right "#unrestricted
Point has
    x in 0 to 9
    add(self, n in 0 to 9) in 0 to 18: self.x + n
";
        Flaw MissingMethod "missing-method"
            "a type leaves out a method of its trait"
            "A type that provides a trait writes every method the trait declares without a body."
            wrong "Gauge has
    reading(self) in 0 to 9

#unrestricted
Tank is in 0 to 9
Tank has Gauge
" right "Gauge has
    reading(self) in 0 to 9

#unrestricted
Tank is in 0 to 9
Tank has Gauge
    reading(self) in 0 to 9: 5
";
        Flaw TraitMethodMismatch "trait-method-mismatch"
            "a method is not declared as its trait declares it"
            "The parameters, the result and its claims are those of the trait. Copy them from there."
            wrong "Gauge has
    reading(self) in 0 to 9

#unrestricted
Tank is in 0 to 9
Tank has Gauge
    reading(self) in 0 to 100: 100
" right "Gauge has
    reading(self) in 0 to 9

#unrestricted
Tank is in 0 to 9
Tank has Gauge
    reading(self) in 0 to 9: 5
";
        Flaw TraitNotProvided "trait-not-provided"
            "this type does not provide the trait asked for"
            "A type provides a trait when its declaration says so. Give another type, or add the trait to this one."
            wrong "Gauge has
    reading(self) in 0 to 9

#unrestricted
Tank is in 0 to 9
Tank has Gauge
    reading(self) in 0 to 9: 5

#unrestricted
Pipe is in 0 to 9

#unrestricted
Panel(source has Gauge) has value source

show(p Panel(Pipe)): return
" right "Gauge has
    reading(self) in 0 to 9

#unrestricted
Tank is in 0 to 9
Tank has Gauge
    reading(self) in 0 to 9: 5

#unrestricted
Pipe is in 0 to 9

#unrestricted
Panel(source has Gauge) has value source

show(p Panel(Tank)): return
";
        Flaw WrongArrayLength "wrong-array-length"
            "an array has another length than the one expected"
            "The length is part of an array's type. Give as many elements as the type says."
            wrong "zeros() [0 to 9; 4]: [0; 3]
" right "zeros() [0 to 9; 4]: [0; 4]
";
        Flaw InvalidArrayType "invalid-array-type"
            "this is not how an array is declared"
            "An array names one type and a length known while compiling, as in `[Byte; 4]`."
            wrong "#unrestricted
Digit is in 0 to 9

Row has cells [Digit]
" right "#unrestricted
Digit is in 0 to 9

Row has cells [Digit; 4]
";
        Flaw MixedElements "mixed-elements"
            "the elements of an array are not all alike"
            "An array holds values of one type. Give every element that type."
            wrong "f() in 0 to 1:
    values := [1, 'one']
    1
" right "f() in 0 to 1:
    values := [1, 2]
    1
";
        Flaw InvalidLength "invalid-length"
            "a length cannot be worked out from this"
            "A length is a sum of numbers and number parameters, each times a constant, and is never below 0.";
        Flaw LengthNotShown "length-not-shown"
            "an array is not shown to have the length asked for"
            "The two lengths must be known to be equal. Take the length from the array itself, or test it first.";
        Flaw NoSuchSlot "no-such-slot"
            "an array has no slot of this number"
            "Slots are counted from 0, so the last one is the length less 1."
            wrong "last(values [0 to 9; 4]) in 0 to 9: values.[4]
" right "last(values [0 to 9; 4]) in 0 to 9: values.[3]
";
        Flaw IndexMayBeOutside "index-may-be-outside"
            "an index is not shown to be within the array"
            "On some path the index can reach the length or go below 0. Test it first, as in `when index < length`."
            wrong "pick(values ref [0 to 9; 4], i in 0 to 9) in 0 to 9:
    values.[i]
" right "pick(values ref [0 to 9; 4], i in 0 to 9) in 0 to 9:
    when i < 4 then values.[i] else 0
";
        Flaw DivisorMayBeZero "divisor-may-be-zero"
            "a number may be divided by zero"
            "The divisor can be 0 on some path. Test it first, or take one whose range leaves 0 out."
            wrong "share(cake in 0 to 100, people in 0 to 8) in 0 to 100:
    cake / people
" right "share(cake in 0 to 100, people in 0 to 8) in 0 to 100:
    when people > 0 then cake / people else 0
";
        Flaw ShiftOutOfRange "shift-out-of-range"
            "a number is shifted by too many bits"
            "A shift moves at least 0 bits and fewer than the compiler's limit. Test the amount first, or give its type that range."
            wrong "f(n in 0 to 1, by in 0 to 300) in 0 to 1: n >> by
" right "f(n in 0 to 1, by in 0 to 8) in 0 to 1: n >> by
";
        Flaw NumberTooLarge "number-too-large"
            "a number here is too large for the compiler to work with"
            "The compiler works out numbers exactly, up to a limit this passes. Use smaller numbers, or narrow the types they come from.";
        Flaw NoExactValue "no-exact-value"
            "a constant has no exact value"
            "A constant is a whole number. This divides by zero, leaves a remainder, or grows past what the compiler can work with."
            wrong "half := 1 / 0
" right "half := 4 / 2
";
        Flaw MalformedNumber "malformed-number"
            "this number is not written as the language has it"
            "Digits may be grouped with a single `_` between two of them, as in `1_000`.";
        Flaw InvalidEscape "invalid-escape"
            "a text has a backslash that starts no escape"
            "Write a backslash itself as `\\\\`."
            wrong "path := \"a\\ b\"
" right "path := \"a\\\\ b\"
";
        Flaw InvalidRange "invalid-range"
            "this is not a range"
            "A range is written by its two ends, as in `in 0 to 9`, and a type for one as `Name is in 0 to 9`."
            wrong "#unrestricted
Digit is 0 to 9
" right "#unrestricted
Digit is in 0 to 9
";
        Flaw EmptyRange "empty-range"
            "no number is in this range"
            "The lower end is above the upper end. Write the smaller number first."
            wrong "#unrestricted
Digit is in 9 to 0
" right "#unrestricted
Digit is in 0 to 9
";
        Flaw ClaimNotShown "claim-not-shown"
            "something this needs is not shown to always hold"
            "A claim, written with `where`, must hold on every path, and on some path the compiler cannot show it. Test it first, require it of a parameter, or promise less."
            wrong "clamp(n in 0 to 9) out in 0 to 9 where out > 0: n
" right "clamp(n in 0 to 9 where n > 0) out in 0 to 9 where out > 0: n
";
        Flaw ImpossibleClaim "impossible-claim"
            "no value can meet what is asked for here"
            "The conditions rule each other out, so this could never run. Loosen one of them."
            wrong "f(n in 0 to 9 where n > 9) in 0 to 9: n
" right "f(n in 0 to 9 where n > 8) in 0 to 9: n
";
        Flaw UnsupportedClaim "unsupported-claim"
            "this cannot be said in a claim"
            "A claim compares names, fields and numbers, with `+`, `-` and `*` between them."
            wrong "f(n in 0 to 9 where n) in 0 to 9: n
" right "f(n in 0 to 9 where n > 2) in 0 to 9: n
";
        Flaw NoWayToEnd "no-way-to-end"
            "a linear domain needs a method that takes `self` and ends it"
            "A value of a linear type must be ended, so its type has to offer a way. Add a method that takes `self`, or mark the type `#unrestricted` when its values may simply be dropped."
            wrong "Ticket is in 0 to 9
" right "Ticket is in 0 to 9
Ticket has
    close(self): return
";
        Flaw Unconsumed "unconsumed"
            "a linear value is neither ended nor moved"
            "A linear value must be used up once on every path: ended by a method that takes it, or moved into the result or a call."
            wrong "Ticket is in 0 to 9
Ticket has
    close(self): return

lose(t Ticket): return
" right "Ticket is in 0 to 9
Ticket has
    close(self): return

lose(t Ticket): t.close()
";
        Flaw UseAfterMove "use-after-move"
            "this value was already moved"
            "A move gives the value away, and nothing is left under the name. Use it before the move, or lend it with `ref`."
            wrong "Ticket is in 0 to 9
Ticket has
    close(self): return

f(t Ticket):
    t.close()
    t.close()
" right "Ticket is in 0 to 9
Ticket has
    close(self): return

f(t Ticket):
    t.close()
";
        Flaw OverwriteLinear "overwrite-linear"
            "assigning here would drop a linear value; it has to be ended or moved first"
            "End or move what is there first, then assign."
            wrong "Ticket is in 0 to 9
Ticket has
    close(self): return

f(t mut Ticket, new Ticket):
    t :: new
" right "Ticket is in 0 to 9
Ticket has
    close(self): return

f(t Ticket, new Ticket):
    t.close()
    new.close()
";
        Flaw CopyOfLinear "copy-of-linear"
            "this would copy a value that cannot be copied"
            "Only a value of an `#unrestricted` type is copied. Move it, or lend it to a call."
            wrong "Ticket is in 0 to 9
Ticket has
    close(self): return

f(t Ticket) [Ticket; 2]: [t; 2]
" right "Ticket is in 0 to 9
Ticket has
    close(self): return

f(t Ticket) [Ticket; 1]: [t]
";
        Flaw LinearField "linear-field"
            "an `#unrestricted` record may only contain unrestricted fields"
            "A copy of the record would copy the field too. Mark the field's type `#unrestricted`, or leave the mark off the record."
            wrong "Ticket is in 0 to 9
Ticket has
    close(self): return

#unrestricted
Seat has ticket Ticket
" right "Ticket is in 0 to 9
Ticket has
    close(self): return

Seat has ticket Ticket
";
        Flaw LinearTypeArgument "linear-type-argument"
            "a linear type cannot be passed to an `#unrestricted` type, which may only hold unrestricted things"
            "A copy of the outer value would copy what it holds. Give an unrestricted type, or leave the mark off the outer one."
            wrong "Ticket is in 0 to 9
Ticket has
    close(self): return

#unrestricted
Box(item) has value item

f(b ref Box(Ticket)): return
" right "Ticket is in 0 to 9
Ticket has
    close(self): return

Box(item) has value item

f(b ref Box(Ticket)): return
";
        Flaw MoveOutOfBorrow "move-out-of-borrow"
            "a `ref` or `mut` borrow cannot be moved, ended, or returned; only its owner can"
            "The value belongs to whoever lent it. Take it as an owned parameter, or only read it."
            wrong "Ticket is in 0 to 9
Ticket has
    close(self): return

f(t ref Ticket): t.close()
" right "Ticket is in 0 to 9
Ticket has
    close(self): return

f(t Ticket): t.close()
";
        Flaw EndEscape "end-escape"
            "an `end` value must be ended in this function and cannot escape through a result"
            "End it here, or take it without `end`.";
        Flaw BorrowConflict "borrow-conflict"
            "a value is borrowed and used in a way that conflicts within one call"
            "While a value is lent `mut`, nothing else may use it, and while it is lent `ref`, nothing may change it. Do one after the last use of the other."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

join(a mut Point, b ref Point):
    a.x :: b.y

f(p mut Point):
    join(p, p)
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

join(a mut Point, b ref Point):
    a.x :: b.y

f(p mut Point, q ref Point):
    join(p, q)
";
        Flaw BorrowEscape "borrow-escape"
            "a borrow cannot outlive the value it borrows: it would be returned or stored beyond its source's scope"
            "A local ends with its function, and a borrow of it would then point at nothing. Return the value itself."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

f() ref Point:
    p: Point(x: 1, y: 2)
    p
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

f() Point:
    p: Point(x: 1, y: 2)
    p
";
        Flaw MisplacedBorrow "misplaced-borrow"
            "`ref` or `mut` is written where no loan is made"
            "The declared type of what receives a value decides whether it is lent. Write only the value here.";
        Flaw WrongBorrowBinding "wrong-borrow-binding"
            "a borrow is bound with the wrong sign"
            "A `ref` borrow is bound with `:=`, since it never changes, and a `mut` borrow with `:`."
            wrong "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

reset(p mut Point):
    p.x :: 0

f(p mut Point):
    held mut Point := p
    reset(held)
" right "#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

reset(p mut Point):
    p.x :: 0

f(p mut Point):
    held mut Point: p
    reset(held)
";
        Flaw NotMutable "not-mutable"
            "only a `mut` parameter or a `:` local can be reassigned with `::`"
            "A name bound with `:=` keeps its value, and a parameter is changed only when it is `mut`. What is lent `ref` is only read."
            wrong "f(n in 0 to 9) in 0 to 9:
    n :: 1
    n
" right "f(n mut in 0 to 9) in 0 to 9:
    n :: 1
    n
";
        Flaw NeedsUnchecked "needs-unchecked"
            "this operation stops being checked; do it in a function marked `#unchecked`"
            "The compiler cannot prove that this is safe. The mark says that you have made sure of it yourself."
            wrong "#unrestricted
Address is in 0 to 18446744073709551615

f(at Address) in 0 to 1:
    cells: at as mut [0 to 9; 4]
    1
" right "#unrestricted
Address is in 0 to 18446744073709551615

#unchecked
f(at Address) in 0 to 1:
    cells: at as mut [0 to 9; 4]
    1
";
        Flaw InvalidMemoryView "invalid-memory-view"
            "this is not an address"
            "Only an address can be looked at as an array.";
        Flaw InvalidMachineCode "invalid-machine-code"
            "this cannot be run as machine code"
            "Only the bytes of an object file, known while compiling, are given a function type.";
        Flaw InvalidFunctionType "invalid-function-type"
            "this is not how a function type is written"
            "A function type gives each parameter a name and a type, taken by value, and makes no claims.";
        Flaw MisplacedAttribute "misplaced-attribute"
            "an attribute stands above something it cannot mark"
            "Each attribute marks one kind of declaration, on the line before it."
            wrong "#wrap
f() in 0 to 9: 1
" right "#wrap
#unrestricted
Byte is in 0 to 255
";
        Flaw RepeatedAttribute "repeated-attribute"
            "an attribute is written twice"
            "Remove one of the two."
            wrong "#wrap
#wrap
#unrestricted
Byte is in 0 to 255
" right "#wrap
#unrestricted
Byte is in 0 to 255
";
        Flaw SecondEntry "second-entry"
            "two functions are marked as the start of the program"
            "A program starts in one place. Mark only one function `#entry`."
            wrong "#entry
a() in 0 to 1: 0

#entry
b() in 0 to 1: 0
" right "#entry
a() in 0 to 1: 0

b() in 0 to 1: 0
";
        Flaw StatementOutsideFunction "statement-outside-function"
            "only declarations stand at the top of a file"
            "A statement runs when its function is called. Put it in one."
            wrong "5
" right "five() in 0 to 9: 5
";
        Flaw NestedFunction "nested-function"
            "a function is declared inside another"
            "Declare it at the top of the file, and give it what it needs as parameters."
            wrong "outer() in 0 to 9:
    inner() in 0 to 9: 2
    inner()
" right "inner() in 0 to 9: 2

outer() in 0 to 9: inner()
";
        Flaw MisplacedReturn "misplaced-return"
            "a `return` cannot stand here"
            "`return` leaves a function early. The last line of a body is its result without it, and nothing may follow it."
            wrong "f() in 0 to 9:
    return 1
    2
" right "f() in 0 to 9:
    1
";
        Flaw ExtraInDeclaration "extra-in-declaration"
            "a declaration carries something that belongs to another kind"
            "Only a parameter is `ref`, `mut` or `end`, and only a function names its result. Leave it out here.";
        Flaw InvalidResultList "invalid-result-list"
            "these results are not written as a list"
            "Several results are each given a name and a type.";
        Flaw InvalidParameter "invalid-parameter"
            "a parameter has no default value"
            "Remove it, and give the value in each call."
            wrong "f(n: 2) in 0 to 9: n
" right "f(n in 0 to 9) in 0 to 9: n
";
        Flaw InvalidField "invalid-field"
            "a field is only a name and a type"
            "Remove what follows the type.";
        Flaw InvalidImport "invalid-import"
            "this is not how a name is imported"
            "A module path stands before `use`, as in `core.memory use Name`.";
        Flaw InvalidQuery "invalid-query"
            "this query is not asked this way"
            "`#size(Type)` and `#alignment(Type)` take one type, and give one number."
            wrong "f() in 0 to 99: #size
" right "#unrestricted
Digit is in 0 to 9

f() in 0 to 99: #size(Digit)
";
        Flaw LoopGivesNoValue "loop-gives-no-value"
            "a loop gives no value"
            "Change a local declared before the loop, and use it after."
            wrong "f() in 0 to 9:
    for i in 0 to 9 do
        i
" right "f() in 0 to 9:
    last in 0 to 9: 0
    for i in 0 to 9 do
        last :: i
    last
";
        Flaw CannotLoopOver "cannot-loop-over"
            "this cannot be looped over"
            "A loop goes over a range, an array or a sequence."
            wrong "f(n in 0 to 9):
    for i in n do
        ()
" right "f():
    for i in 0 to 9 do
        ()
";
        Flaw BranchesDisagree "branches-disagree"
            "the branches do not agree"
            "Every path must give the same type, and leave each value moved or not moved alike.";
        Flaw EndlessRecursion "endless-recursion"
            "a function has no way to end"
            "Every path calls the function again. Add a path that gives a result without it.";
        Flaw TooManyOutcomes "too-many-outcomes"
            "a function makes too many outcome combinations of its calls; split it or make the unused call's result explicit"
            "The checker follows each outcome of each call, and they multiply. Split the function.";
        Warn RedundantTerminal "redundant-terminal"
            "a method ends a value that needs no ending"
            "The type is `#unrestricted`, so its values may simply be dropped. Remove the method."
            wrong "#unrestricted
Ticket is in 0 to 9
Ticket has
    close(self): return

" right "#unrestricted
Ticket is in 0 to 9
";
        Warn UnreachableCode "unreachable-code"
            "this never runs"
            "What is known here rules it out. Remove it, or loosen the condition."
            wrong "f(n in 0 to 9) in 0 to 1: when n > 9 then 1 else 0
" right "f(n in 0 to 9) in 0 to 1: when n > 8 then 1 else 0
";
        Warn Hole "hole"
            "this is not written yet"
            "`#todo` stands for code still to be written, and stops the program when it is reached. Write what belongs there."
            wrong "f() in 0 to 9: #todo
" right "f() in 0 to 9: 5
";
        Warn UnusedValue "unused-value"
            "a value is worked out and not used"
            "Bind it to a name and use it, or remove it."
            wrong "f(n in 0 to 9) in 0 to 9:
    n + 1
    n
" right "f(n in 0 to 9) in 0 to 9:
    n
";
        Warn RedundantReturn "redundant-return"
            "the last line needs no `return`"
            "A body gives its last line as the result. Remove the word `return`."
            wrong "f() in 0 to 9:
    return 5
" right "f() in 0 to 9:
    5
";
    }
}
