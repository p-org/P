//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: pex, pex+dpor, pex+ample
//@ expect-machine: Collector
//@ expect-message: B after A

// Depth-first search first finds the bug in which A's message comes first. Without that message the
// shorter schedule fails another assertion; the shrinker must not swap one bug for the other.

event eA;
event eB;

machine Collector {
    var n: int;

    start state S {
        on eA do {
            n = n + 1;
        }
        on eB do {
            if (n == 0) {
                assert false, "B alone";
            }
            assert false, "B after A";
        }
    }
}

machine A(c: machine) {
    start state S {
        entry {
            send c, eA;
        }
    }
}

machine B(c: machine) {
    start state S {
        entry {
            send c, eB;
        }
    }
}

machine Main {
    start state S {
        entry {
            var c: machine;
            c = new Collector();
            new A(c);
            new B(c);
        }
    }
}

test tcShrink {
  system { Main, A, B, Collector };
  main Main;
}
