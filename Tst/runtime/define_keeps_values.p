//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ expect: pass
//@ verify-replay: true
// A definition keeps the values that variables, fields and parameters have where it stands. The
// driver can define things in its functions, in its `exit` code and in later states.
event eAsk: machine;
event eTell: int;

enum Color { RED, GREEN }

pure weight(n: int): int;
pure self(): machine;
pure members(): set[machine];
pure name(c: Color): string;
pure factorial(n: int): int;
pure fits(m: machine, n: int): bool = m in members() && n < limit;
const limit: int;
const first: Color;

machine Worker {
    start state Init {
        on eAsk do (from: machine) {
            assert fits(this, 1);
            assert !fits(this, 9);
            assert !fits(from, 1);
            assert self() == from && first == GREEN && factorial(5) == 120;
            send from, eTell, weight(10);
        }
    }
}

machine Driver(extra: int) {
    var field: int;
    var workers: set[machine];

    start state Init {
        entry {
            var here: int = 5;
            field = 100;
            workers += (new Worker());
            define_weight(here);
            here = 6;
            field = 200;
            assert weight(1) == 1 + 5 + 100 + extra;
            define self() = this;
            define members() = workers;
            workers += (new Worker());
            assert members().size() == 1 && workers.size() == 2;
            goto Run;
        }
        exit {
            define limit = 9;
        }
    }

    state Run {
        entry {
            define name(c) = if (c == RED) "red" else f"not red but {c}";
            assert name(RED) == "red";
            assert name(GREEN) == "not red but GREEN", name(GREEN);
            for (w in members()) {
                send w, eAsk, this;
            }
        }
        on eTell do (n: int) {
            assert n == 10 + 5 + 100 + extra, f"{n}";
        }
    }

    fun define_weight(n: int) {
        define weight(m) = m + n + field + extra;
    }
}

test tc {
    system { Driver, Worker };
    main Driver(7);
    define first = GREEN;
    define factorial(n) = if (n <= 1) 1 else n * factorial(n - 1);
}
