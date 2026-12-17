Marks the function a program starts at.

When the program runs, the system calls the function directly below `#entry` itself. A module
has at most one, and nothing may come between the marker and the function.

The entry function takes numbers and returns a number within `0 to 255` that becomes the
process's exit status. On macOS the system passes the argument count, the address of the
arguments and the address of the environment, in that order; an entry takes as many as it needs.

# Examples

```gin
#entry
main() in 0 to 255: 0
```

An entry that answers how many arguments it was started with:

```gin
#entry
main(count in 0 to 2147483647) in 0 to 255: count % 256
```
