//@ mode: conformance
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, rust-emit

// 'last' fails on an empty sequence. Here the sequence comes from a call.

event eRun: int;

machine Worker {
    var log: seq[int];
    start state S {
        on eRun do (n: int) {
            if (n == 1) log.append(n);
            assert Take().last() == 1;
        }
    }

    fun Take(): seq[int] {
        var all = log;
        log = default(seq[int]);
        return all;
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
