Marks the function a program starts at.

When the program runs, the system calls the function directly below `#entry` itself. A module
has at most one, and nothing may come between the marker and the function. It cannot be generic,
since nothing gives it type arguments.

What it takes and how it ends are the program's to choose: the compiler only says where it starts.
On macOS the system hands it `core.os.darwin`'s `Process`: the argument count, the address of the
arguments and the address of the environment. A `Process` is linear, so the program must end it.

# Examples

```gin
core.os.darwin use Process

#entry
main(process Process):
    process.exit(0)
```

A program that ends with how many arguments it was started with:

```gin
core.os.darwin use Process

#entry
main(process Process):
    count: process.count
    process.exit(count % 256)
```
