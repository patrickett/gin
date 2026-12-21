//! Capability-focused Gin source fixtures shared by integration tests.
//!
//! Integration tests write these into temp packages to exercise parsing,
//! resolution, hover, and LSP span mapping against a realistic core-library layout.

pub const BOOL_GIN: &str = r#"core use Happy
core use ToString

--- `Bool` represents a value, which could only be either `True` or `False`.
---
--- ## Basic usage
---
--- `Bool` implements various traits, such as BitAnd, BitOr, Not, etc.,
--- which allow us to perform boolean operations using &, | and !.
---
--- `if` requires a `Bool` value as its conditional.
Bool is .True or .False
Bool has Happy and ToString
    Happy.value: Bool.True
    ToString.to_string: when self then 'true' else 'false'


false := Bool.False
true  := Bool.True


-- is_empty(v Maybe(x)) Bool:
--     if v is None return True
-- return False
"#;

pub const INT_GIN: &str = r#"--- The 8-bit signed integer type.
SignedTinyInt is in -128 to 127
--- The 16-bit signed integer type.
SignedSmallInt is in -32768 to 32767
--- The 32-bit signed integer type.
SignedInt is in -2147483648 to 2147483647
--- The 64-bit signed integer type.
SignedBigInt is in -9223372036854775808 to 9223372036854775807
--- The 128-bit signed integer type.
SignedLargeInt is in -170141183460469231731687303715884105728 to 170141183460469231731687303715884105727
--- The 8-bit unsigned integer type.
TinyInt is in 0 to 255
--- The 16-bit unsigned integer type.
SmallInt is in 0 to 65535
--- The 32-bit unsigned integer type.
Int is in 0 to 4294967295
--- The 64-bit unsigned integer type.
BigInt is in 0 to 18446744073709551615
--- The 128-bit unsigned integer type.
LargeInt is in 0 to 340282366920938463463374607431768211455


--- Alias for the 8-bit unsigned integer type.
Byte is TinyInt
"#;

/// Record field types that reference undeclared tags (`List`, `Byte`) without imports.
pub const STRING_GIN_SOURCE: &str = "\
String has bytes List(Byte)\n\
\n\
ToString has to_string String\n\
";

pub const INDEXED_COPY: &str = r#"Byte is in 0 to 255
Byte has
    finish(self):
        return
    #unchecked
    copy(self ref) Self: return deref self
replace(previous Byte, next Byte) Byte: return next
copy(source ref Buffer(Byte,4), destination mut Buffer(Byte,4), count is in 0 to 4):
    when count is 0 then
        return
    for index in 0 to count - 1
        destination.[index] :: replace(destination.[index], source.[index].copy)
    return
forward(source ref Buffer(Byte,4), destination mut Buffer(Byte,4), count is in 0 to 4): return copy(source, destination, count)
run(count is in 0 to 4) Buffer(Byte,4):
    source Buffer(Byte,4): [3,17,128,255]
    destination Buffer(Byte,4): [41;4]
    forward(source, destination, count)
    return destination

read_copied(count is in 0 to 4, index is in 0 to 3) Byte: return run(count).[index]

#fixed_array(element,count)
Buffer(element,count BigInt) has
    finish(self):
        return
"#;
