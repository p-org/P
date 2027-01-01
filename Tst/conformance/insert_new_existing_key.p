//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, rust-emit

// 'insertNew' fails if the key is there already.

event eRun: int;

machine Worker {
    var ages: map[string, int];
    start state S {
        on eRun do (n: int) {
            ages.insertNew("a", n);
            assert ages["a"] == 1;
        }
    }
}

machine Main {
    start state S {
        entry {
            var w = new Worker();
            send w, eRun, 1;
            send w, eRun, 2;
        }
    }
}

test tcFails {
  system { Main, Worker };
  main Main;
}
