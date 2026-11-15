Makes a function a typed write to memory.

The function below `#store` has no body: a call to it writes one element through a pointer. It
takes the element type, a borrowed pointer to elements of that type, an index and the value to
write, and returns nothing. The index is an ordinary number, so its type says how far from the
pointer the write may reach.

Its read counterpart is `#load`.

# Examples

```gin
#unrestricted
Byte is in 0 to 255

#load
load(element Type, pointer ref @element, index in 0 to 15) element

#store
store(element Type, pointer ref @element, index in 0 to 15, value element) ()

swap(pointer ref @Byte, from in 0 to 15, into in 0 to 15):
    value: load(Byte, pointer, from)
    store(Byte, pointer, into, value)
```
