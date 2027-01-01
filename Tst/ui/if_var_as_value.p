//@ mode: compile-fail
// Only the statement can take the value out of an option.

fun First(o: option[int]): int {
    return if (var x = o) x else 0; //~ ERROR E0010: `if (var x = ..)` is a statement and gives no value
    //~ HELP write `o.getOr(d)` for the value inside an option `o`, or `d` if it has none
}

fun Second(o: option[int]): int {
    if (var x = o) {
        return x;
    }
    return o.getOr(0);
}
