Marks the function a program starts at.

When the program runs, the system calls the function directly below `#entry` itself. A module
has at most one, and nothing may come between the marker and the function. It cannot be generic,
since nothing gives it type arguments.

What it takes and how it ends are the program's to choose: the compiler only says where it starts.
On macOS the system passes the argument count, the address of the arguments and the address of
the environment, in that order, which is what `os.process` gives as a `Process`. A `Process` is
linear, so a program that takes one must end it.

# Examples

```gin
os.process use Process

#entry
main(process Process): process.exit(0)
```

A program that ends with how many arguments it was started with:

```gin
os.process use Process

#entry
main(process Process):
    count: process.count
    process.exit(count % 256)
```
