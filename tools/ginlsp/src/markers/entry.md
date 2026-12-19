Marks where a program is entered.

A module has at most one, and nothing may come between the marker and what it marks. A built
program is entered by code: `#entry` marks the code binding whose object the system starts, and
the compiler only gives that object to the linker. What the code does is a library's to say. On
macOS, `os.macho`'s `start` is the object `main`, which goes on to the function it names with what
the system gives `main`: the argument count, the address of the arguments and the address of the
environment, in that order, which is what `os.process` gives as a `Process`. A `Process` is
linear, so a program that takes one must end it.

`#entry` on a function marks where the interpreter starts a program; a build refuses it.

# Examples

```gin
os.macho use start
os.process use Process

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process): process.exit(0)
```

A program that ends with how many arguments it was started with:

```gin
os.macho use start
os.process use Process

#entry
#unchecked
main: start('app.enter') as (process Process)

enter(process Process):
    count: process.count
    process.exit(count % 256)
```
