Marks a function whose body does something the checker cannot prove.

Viewing an address as an array and owning the memory at an address are accepted only in the body of a function marked `#unchecked`. The marker says that the author
has checked what the compiler could not, for every input the function accepts. Callers need no
marker: the function is called like any other.

A function whose body is fully checked is not marked: the marker is refused where nothing needs
it. Keep marked functions small, so that the marked code of a program is a short list to review.

Code is marked the same way: a value given a function type is the memory image of an object
file that defines the function, worked out while compiling. The compiler gives the file to the
linker as it is and calls the function by its symbol, `module.name`; the marker is the author's
word that the code does what the type says.

# What a view promises

An address is a number: the compiler does not know what it names, or whether two addresses
name the same bytes. The author of a view vouches for it, for as long as the view lives:

- `address as ref [T; n]`: the `n` elements are memory the program owns, they hold values of
  `T`, and nothing writes them.
- `address as mut [T; n]`: the `n` elements are memory the program owns, and nothing else reads
  or writes them.

- `address as [T; n]`: the `n` elements are memory that nothing else in the program owns or
  reads, and that stays until the program gives it back, and they hold values of `T`. Memory
  that holds no value is owned as bytes.

Memory that is owned needs no marker from there on. `bytes as [T; 1]` is room for one `T` with
nothing in it, when the bytes are proved to be exactly as many as it takes, and the same cast
makes the room bytes again once every value was moved out. A linear value is moved only through
memory that is owned: a view does not say whether a slot holds one.
Two pieces are one again with `(front, back) as [Byte; n]`, where the second is proved to start
at the address the first ends at.

The other way needs no marker: `bytes as Address` is the number the bytes start at.

A view is used like any other borrow once made, so code that receives one relies on these
promises without seeing where it came from.

Part of the promise is checked. While one view is held, another may be made only when the
two are proved apart: one ends at or before the address the other starts at. Two `ref` views
may overlap. The proof is the ordinary one for numbers, so a claim such as
`where low + 4 <= high`, or an address worked out as `low + count`, is enough.

A function given only values may return the view, or a record that holds it: the caller then has
memory that is borrowed from nothing in the program, and only the author knows how long it lasts.
A function that was lent something may not return a view of an address it copied out of it. It
views the address where it is, so what it was lent stays borrowed while the view is held.

What stays the author's word is where the address came from: that the memory is the
program's, and that no view of it is held somewhere the function cannot see.

The compiler relies on these promises when it optimizes: a function that takes two arrays
assumes that a write through one is never read through the other. A broken promise is
therefore not only a wrong value but a program whose behaviour the compiler does not define.

# Examples

```gin
#unrestricted
Address is in 0 to 18446744073709551615

#unrestricted
Byte is in 0 to 255

#unchecked
first(address Address) Byte:
    region := address as ref [Byte; 1]
    region.[0]
```

```gin
core.os.arm64 use Word
core.os.macho use import

#unchecked
exit: import('app.exit', 'exit', '-lSystem') as (status Word)
```
