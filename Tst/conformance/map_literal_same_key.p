//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, rust-emit

// Two keys of a map literal turn out to be equal.
event eGo: int;

machine Worker {
    start state S {
        on eGo do (n: int) {
            var m = {1: "a", n: "b", n + 1: "c"};
            assert m.size() == 3;
            m = {2: "a", n: "b"};
        }
    }
}

machine Main {
    start state S {
        entry { send new Worker(), eGo, 2; }
    }
}

test tc {
  system { Main, Worker };
  main Main;
}
