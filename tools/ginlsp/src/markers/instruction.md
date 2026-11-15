Makes a function stand for machine instructions.

The function below `#instruction` has no body: a call to it emits the text in the marker. The
text belongs to the target being compiled for, and the compiler does not interpret it. A `;`
starts a new line, and `$name` stands for the parameter called `name`, as in `bl $target`.

The function takes the type of its inputs, the type of its outputs and the inputs themselves,
and returns the outputs. Those are records whose fields are pinned to registers with
`#register`, which is how values reach the instruction and come back from it.

# Examples

An instruction with nothing to pass in or out:

```gin
#unrestricted
Nothing has

#instruction('brk #0')
trap(input Type, output Type, inputs input) output

stop() in 0 to 9:
    trap(Nothing, Nothing, Nothing())
    0
```

A system call that reads its arguments from registers:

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
