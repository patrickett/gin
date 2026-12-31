use super::traits::codes;

codes! {
    CodegenCode {
        Flaw Internal "compiler-bug"
            "the compiler failed on a program it had accepted"
            "This is a mistake in the compiler, not in your program. Please report it with the program that shows it.";
        Flaw InvalidStackStorage "stack-too-large"
            "a function keeps more on the stack than it can hold"
            "Use a smaller array, or memory asked for while the program runs.";
    }
}
