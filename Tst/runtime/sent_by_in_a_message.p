//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact
//@ expect: bug(InvariantViolation)
//@ expect-message: `(if ((e sentBy m.other) && !(e before e)) m.first else m.second)` has no key 3
// The message names the part that has no value in the words of the language.

event eDone;

machine Worker {
    start state S {
        entry {
            send this, eDone;
        }
        ignore eDone;
    }
}

machine Main {
    var other: Worker;
    var first: map[int, int];
    var second: map[int, int];

    start state S {
        entry {
            other = new Worker();
        }
    }
}

invariant read: forall (e: eDone, m: Main) :: (if (e sentBy m.other && !(e before e)) m.first else m.second)[3] == 0; //~ BUG

test tc {
    system { Main, Worker };
    main Main;
}
