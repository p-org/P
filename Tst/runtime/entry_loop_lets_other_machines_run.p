//@ mode: check
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect-machine: Other
//@ expect-message: other machine ran

// `Loop` leads back to itself without a `receive`, so its entry code is a step of its own
// (SEMANTICS 2.5b). Other machines run between two rounds.

machine Main {
    start state Init {
        entry {
            new Other();
            goto Loop;
        }
    }
    state Loop {
        entry {
            goto Loop;
        }
    }
}

machine Other {
    start state Init {
        entry {
            assert false, "other machine ran";
        }
    }
}

test tcOtherRuns {
  system { Main, Other };
  main Main;
}
