Lets values of a type be copied and dropped freely, like plain numbers.

Without it a type is *linear*: every value must be consumed exactly once. It cannot be copied
and cannot be silently discarded, so the checker can prove that whatever a value owns is
released. Integers and text are always unrestricted; arrays and generic values are
always linear.

An array whose elements are unrestricted has nothing to end, so it may go out of scope
unused. It is still moved and never copied: a copy of an array is written out.

With `#unrestricted`, a value can be used any number of times, or not at all, and `[value; n]`
may repeat it. A domain's number becomes open, so any code can compute with it (`b + 1`), and
the domain no longer needs a method that ends its values.

Every field and variant payload of an unrestricted type must be unrestricted too. A `ref` field
is fine; a field holding an exclusive (`mut`) borrow is not, since it cannot be copied.

Adding `#unrestricted` later is a compatible change. Removing it breaks code that copies or
drops values.

# Examples

A linear handle is lent with `ref` as often as needed, and ended exactly once:

```gin
FileId is in 0 to 255

FileId has
    peek(self ref): ()
    close(self): ()

finish(id FileId):
    id.peek
    id.close
```

Calling `id.close` twice is a use after move, and returning without calling it leaves the value
unconsumed.

An unrestricted record can be passed along, reused and ignored:

```gin
#unrestricted
Point has
    x in 0 to 9
    y in 0 to 9

sum(p Point) in 0 to 18: p.x + p.y

both(p Point) in 0 to 36: sum(p) + sum(p)
```
