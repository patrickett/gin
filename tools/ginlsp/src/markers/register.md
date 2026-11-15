Pins a field to a machine register.

`#register('x0')` places the field in that register whenever a value of the record goes into or
comes out of an `#instruction` function. Register names belong to the target, such as `x0`,
`x16`, `lr` and `nzcv` on arm64. The compiler does not check them beyond requiring a plain name.
Two fields of one record cannot share a register.

# Examples

```gin
#unrestricted, #wrap
Word is in 0 to 18446744073709551615

#unrestricted
Exit has
    #register('x0')
    code Word
    #register('x16')
    call Word

#instruction('svc #0x80')
syscall(input Type, output Type, inputs input) output
```
