Marks the function a program starts at.

When the program runs, the function directly below `#entry` is called first. A module has at
most one, and nothing may come between the marker and the function.

The entry function takes no parameters. It returns nothing, or a number within `0 to 255` that
becomes the process's exit status.

# Examples

```gin
#entry
main() in 0 to 255: 0
```

A program with no status to report returns nothing:

```gin
#entry
main: ()
```
