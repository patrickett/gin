use super::traits::codes;

codes! {
    LexCode {
        Flaw InvalidFloat "invalid-decimal-number"
            "this is not a number with decimals"
            "Write digits, a dot and digits.";
        Flaw InvalidInteger "invalid-whole-number"
            "this is not a whole number"
            "Write only digits, grouped with `_` if you like."
            wrong "big := 1__000
" right "big := 1_000
";
        Flaw MisalignedDedent "misaligned-indent"
            "this line starts at a depth no block has"
            "A line that ends a block goes back to where an outer block starts."
            wrong "f() in 0 to 9:
        n: 5
    n
" right "f() in 0 to 9:
    n: 5
    n
";
        Flaw OverflowIndent "indent-too-deep"
            "this line is indented too deeply"
            "Move the inner blocks to functions of their own.";
        Flaw UnclosedString "unclosed-text"
            "a text has no closing quote"
            "Close it on the line it starts on."
            wrong "name: 'gin
" right "name() := 'gin'
";
        Flaw UnexpectedCharacter "unexpected-character"
            "this character has no meaning here"
            "Remove it. It may have been pasted from a text that uses other quotes or dashes."
            wrong "f() in 0 to 9: 5 ` 2
" right "f() in 0 to 9: 5 - 2
";
    }
}
