//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ engines: pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect-machine: Order
//@ expect-message: e1 before e2

// If `B` runs first, the `assume` discards the run at `A`'s announcement. The discarded step still
// conflicts with `B`'s, so the other order must be explored too.

event e1;
event e2;

spec Order observes e1, e2 {
    var seen2: bool;

    start state Watching {
        on e2 do {
            seen2 = true;
        }
        on e1 do {
            assume !seen2;
            assert false, "e1 before e2";
        }
    }
}

machine A {
    start state S {
        entry {
            announce e1;
        }
    }
}

machine B {
    start state S {
        entry {
            announce e2;
        }
    }
}

machine Main {
    start state S {
        entry {
            new B();
            new A();
        }
    }
}

test tcAssume {
  system { Main, A, B };
  main Main;
  check Order;
}
