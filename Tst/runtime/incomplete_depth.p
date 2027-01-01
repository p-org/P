//@ mode: check
//@ buffer: queue=incomplete(depth), perSender=incomplete(depth), bag=incomplete(depth)
//@ engines: pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ max-depth: 20
//@ expect-note: not a pass

// The counter grows without end, and the bug lies beyond the depth bound: a search that stops at
// the bound must say so instead of passing.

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
