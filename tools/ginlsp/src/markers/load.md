Makes a function a typed read from memory.

The function below `#load` has no body: a call to it reads one element through a pointer. It
takes the element type, a borrowed pointer to elements of that type and an index, and returns
the element. The index is an ordinary number, so its type says how far from the pointer the read
may reach.

Its write counterpart is `#store`.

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
