Suggests placing a method's body at each of its calls.

`#inline` is a hint to the compiler, which is free to ignore it. It never changes what a program
means, so adding or removing it is always safe. It applies to methods, not fields.

# Examples

```gin
#unrestricted
Money is in 0 to 100

Money has
    #inline
    double(self) in 0 to 200: self + self
```
