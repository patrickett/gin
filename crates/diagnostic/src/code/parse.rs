use super::traits::codes;

codes! {
    SyntaxCode {
        Flaw UnexpectedToken "unexpected-token"
            "this is not expected here"
            "The text up to here can only go on in certain ways, and this is not one of them. Look for a missing or extra sign just before it."
            wrong "add(a in 0 to 9, b in 0 to 9 in 0 to 18: a + b
" right "add(a in 0 to 9, b in 0 to 9) in 0 to 18: a + b
";
        Flaw UnexpectedTokenInFormatString "unexpected-token-in-text"
            "this is not expected inside a text"
            "Between the brackets of a text stands one expression, whose value is put there.";
        Flaw UnknownCompilerQuery "unknown-query"
            "the compiler has no query of this name"
            "A name after `#` asks the compiler for something, and only the names it knows can be asked.";
    }
}
