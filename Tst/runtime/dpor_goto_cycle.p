//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ engines: pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect-machine: Main
//@ expect-message: main bug

// The worker cycles through `goto` for ever and is independent of `Main`. A partial-order
// reduction that always runs the worker first would never run `Main`.

machine Worker {
    start state S {
        entry {
            if ($) goto T;
            goto S;
        }
    }
    state T {
        entry {
            if ($) goto S;
            goto T;
        }
    }
}

machine Main {
    start state Init {
        entry {
            var x: int;
            new Worker();
            x = choose(1);
            assert x == 0, "main bug";
        }
    }
}

test tcGotoCycle {
  system { Main, Worker };
  main Main;
}
