//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Worker
//@ expect-message: two is too many
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ verify-replay: true
//@ verify-shrink: true
//@ schedules: 100
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// The `assume` comes too late to leave the case out: the worker already exists (SEMANTICS 2.1a).
// The second choice checks that a pause in between does not let the setup forget the worker.

machine Worker(n: int) {
    start state S {
        entry {
            assert n != 2, "two is too many";
        }
    }
}

machine Main {
    start state S {
        entry {
            var n: int;
            var other: bool;
            n = choose(3);
            new Worker(n);
            other = $;
            assume n != 2;
        }
    }
}

test tcSetup {
  system { Main, Worker };
  main Main;
}
