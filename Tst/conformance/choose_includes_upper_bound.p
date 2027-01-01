//@ mode: conformance
//@ buffer: queue=bug(AssertionFailure), perSender=bug(AssertionFailure), bag=bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+dpor, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect-machine: Main
//@ expect-message: chose the upper bound

// 'choose(n)' is one of 0 .. n, so 'choose(2)' can be 2. Nothing reads the result of 'choose(3)',
// so the symmetry reduction tries only one of its values. It must not mix up the two.

machine Main {
    start state Init {
        entry {
            var unused: int;
            var x: int;
            unused = choose(3);
            x = choose(2);
            assert x != 2, "chose the upper bound";
        }
    }
}

test tcChooseUpperBound {
  system { Main };
  main Main;
}
