Lets a method be called with an operator.

`#infix('+')` on a method that takes `self` and one operand makes `a + b` call that method. The
operators available are `+ - * / % = < <= > >= & | ^ << >>`, and a type gives each one at most
one method.

# Examples

```gin
#unrestricted
Money is in 0 to 100

Money has
    #infix('+')
    plus(self, rhs Self) in 0 to 200: self + rhs

total(a Money, b Money) in 0 to 200: a + b
```

`total(40 as Money, 2 as Money)` is `42`: `a + b` calls `plus`.
