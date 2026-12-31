//@ mode: compile-pass
// `reachable` is not a reserved word: other things can still have this name.

event eSet: (reachable: int);

fun reachable(n: int): int { return n; }

machine Main {
    var reachable: int;

    start state S {
        entry {
            reachable = reachable(1);
            send this, eSet, (reachable = reachable,);
        }
        on eSet do (p: (reachable: int)) {
            reachable = p.reachable;
        }
    }
}

pure positive(reachable: int): bool = reachable > 0;

/* before */ reachable /* name */ someone /* colon */ : /* body */
    exists (m: Main) :: positive(m.reachable) /* end */;

reachable reachable: exists (e: eSet) :: received e;

// The names of invariants are separate.
invariant someone: forall (m: Main) :: m.reachable >= 0;

test tc [main=Main]: { Main };
