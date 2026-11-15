Makes arithmetic on an integer domain wrap around instead of overflowing.

Normally the checker must prove that every result fits its domain: `b + 1` on a `Byte` is a
flaw unless it can show `b` is below `255`. With `#wrap`, a result stored into the domain is
reduced into its range instead, the way a machine register behaves, so `255 + 1` becomes `0`.

`#wrap` applies only to a named integer domain, `Name is in low to high`. It is usually paired
with `#unrestricted`, and the two can share a line.

Adding or removing `#wrap` is a breaking change.

# Examples

```gin
#unrestricted, #wrap
Byte is in 0 to 255

next(b Byte) Byte: b + 1
```

`next(255 as Byte)` is `0`. Without `#wrap`, `next` is a flaw: nothing proves `b + 1` fits.
