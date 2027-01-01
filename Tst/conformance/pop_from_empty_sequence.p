//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, rust-emit

// 'popBack' fails on an empty sequence.

event eRun: int;

machine Worker {
    var log: seq[int];
    start state S {
        on eRun do (n: int) {
            if (n == 1) log.append(n);
            var last = log.popBack();
            assert last == 1;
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
