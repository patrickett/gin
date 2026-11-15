Hides a field or method from other modules.

Code in the same module can still read the field, call the method and build the type. Code that
imports the type cannot. Because importers cannot fill in a private field, a type with one
cannot be built outside its module, so it usually offers a constructor of its own.

Making the first field private is a breaking change, since importers can no longer build the
type. Once a type has a private field, adding public fields is compatible.

# Examples

```gin
#unrestricted
Account has
    #private
    balance in 0 to 100
    owner in 0 to 9
    open(owner in 0 to 9) Self: Self(balance: 0, owner: owner)
    #private
    audit(self) in 0 to 100: self.balance
```

Other modules see `owner` and `open`, and build an `Account` only through `open`.
