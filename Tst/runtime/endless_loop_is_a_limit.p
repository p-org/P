//@ mode: check
//@ buffer: queue=incomplete(instructions), perSender=incomplete(instructions), bag=incomplete(instructions)
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ schedules: 2

// The checker cannot tell an endless loop from a long one. Reaching the instruction budget is a
// limit, not a failed assertion.

machine Main {
    start state Spinning {
        entry {
            var i: int;
            while (i >= 0) {
                i = i + 1;
            }
        }
    }
}

test tcSpin {
  system { Main };
  main Main;
}
