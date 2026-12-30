//@ verify: unsupported
//@ check: skip
// A property cannot use a value that changes at each call.
event e;
fun Rand(): int;
machine Main {
    var n: int;
    start state S {
        entry {
            n = 1;
        }
        ignore e;
    }
}
Theorem T { invariant x: Rand() == Rand(); }
Proof { prove T; }
test tc [main=Main]: { Main };
