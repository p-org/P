//@ mode: check
//@ buffer: queue=incomplete(states), perSender=incomplete(states), bag=incomplete(states)
//@ engines: pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ max-states: 10
//@ expect-note: not a pass

// The counter grows without end. The bug lies beyond the bound on
// stored states: a search that stops there must say so instead of passing.

event eTick;

machine Main {
    var n: int;

    start state Counting {
        entry {
            send this, eTick;
        }
        on eTick do {
            n = n + 1;
            assert n < 30, "too deep to be seen";
            send this, eTick;
        }
    }
}

test tcDeep {
  system { Main };
  main Main;
}
