//@ mode: compile-fail
// A property cannot use a value that can change at each call.

fun Rand(): int;

machine Main {
    var n: int;
    start state S {
        entry {
            while (n < 3)
                invariant n < Rand(); //~ ERROR E0453: cannot call non-pure function
            {
                n = n + 1;
            }
        }
    }
}

invariant same: Rand() == 1; //~ ERROR E0453: cannot call non-pure function
