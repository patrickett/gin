# The Gin Programming Language

> **⚠️ Experimental** — Gin is in active development. Everything is subject to change. Not yet ready for production use.

Gin is a systems programming language where every type is a user-defined algebraic data type — there are no built-in primitives. It features structural traits, inferred compile-time evaluation (no explicit `const`/`comptime` keywords), and indentation-sensitive syntax.

## Principles

### 1. Small compiler surface area

If it can be written in Gin, it is written in Gin. The compiler knows general mechanisms, never particular types.

- **No built-in types.** Integers, strings, options, results and errors are ordinary library code in `core`. There is no `u32`: an integer is a range like `in 0 to 255`, and anyone can write their own with different bounds or overflow rules.
- **Nothing is known by name.** `ginc` never recognizes a trait, type or function by its name or path. Operators come from `#infix` on ordinary traits (`core.ops.Add` is just a trait), not from a compiler-known `Add`.
- **Few built-ins, including attributes.** A new keyword, attribute or special case needs a reason library code cannot meet. Fixing a record's memory layout for foreign code (like `repr(C)`) is one; making a library type behave better is not.

### 2. If the compiler can know it, it knows it and uses it

Because the language is small, the compiler can reason about all code the same way. Anything it can work out from the code, it must work out and act on, never wait for the user to spell it out.

- **Compile-time evaluation is inferred.** When every input to an expression is known at compile time, its value is computed then, not at runtime. There is no `const` or `comptime` keyword.
- **Representation follows from the type.** A range like `in 0 to 255` tells the compiler how many bits it needs, so it picks the representation.
- **User code is as fast as `core`.** Optimizations work on general structure (ranges, known values, inlining), never on particular library types, so a type you write gets the same treatment as one from `core`.

### Is this change in bounds?

If a change makes `ginc` aware of something defined in `core`, gives a built-in type or trait abilities a user type can't have, or adds syntax for one library concept, it breaks principle 1. If it asks the user to mark something the compiler could work out (a keyword to request compile-time evaluation, a hint naming a representation), it breaks principle 2. Find the general mechanism it needs, or write it in Gin.

## Example

```gin
core.int use Int

--- A tagged union: each case is written with a dot, and may hold a value
#unrestricted
Progress is .Waiting or .Running(done Percent) or .Finished

--- A number type is the range of values it may hold
#unrestricted
Percent is in 0 to 100

--- A record that is copied and dropped freely
#unrestricted
Task has
    priority Int
    progress Progress

    is_urgent(self) Int: when self.priority > 7 then 1 else 0

done(task Task) Percent:
    when task.progress is
        .Waiting then 0
        .Running(done) then done
        .Finished then 100

--- `where` is proved while compiling, so a bad call is refused
remaining(done Percent, goal Percent where goal >= done) Percent: goal - done

--- Without `#unrestricted` a value is linear: it must be ended exactly once
Ticket has
    seat Int

    close(self end):
        self is Ticket(...)
        return

seat_of(ticket Ticket) Int:
    seat: ticket.seat
    ticket.close
    seat

--- Worked out while compiling, because its inputs are known
left := remaining(done(Task(priority: 9, progress: Progress.Running(40))), 100)
```
