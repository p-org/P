//@ mode: check
//@ buffer: queue=bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+bfs, pex+exact
//@ expect-machine: Main
//@ verify-replay: true

// The arguments run from left to right, each once, and before the machine exists.

event eDone: (int, int, machine);

machine Pair(a: int, b: int, c: machine, parent: machine) {
    entry {
        send parent, eDone, (a, b, c);
    }
}

machine Other {
    ignore eDone;
}

machine Main {
    var n: int;

    entry {
        new Pair(a = Next(), b = Next(), c = new Other(), parent = this);
    }
    on eDone do (d: (int, int, machine)) {
        assert d.0 == 1 && d.1 == 2 && d.2 != this && n == 2, "wrong order";
        assert false, "as expected";
    }

    fun Next(): int {
        n = n + 1;
        return n;
    }
}

test tc {
  system { Main, Pair, Other };
  main Main;
}
