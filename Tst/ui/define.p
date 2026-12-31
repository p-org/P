//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// All forms of a definition, and every place that can have one.

event eAsk: machine;
event eTell: (from: machine, weight: int);

enum Color { RED, GREEN }

type tPoint = (x: int, y: int);

pure members(): set[Worker];
pure weight(n: int, scale: int): int;
pure name(c: Color): string;
pure owner(): machine;
pure closest(p: tPoint): option[tPoint];
pure factorial(n: int): int;
// A `pure` function with a body can use one without.
pure isHeavy(n: int): bool = weight(n, 2) > limit;

const limit: int;
const color: Color;
const points: seq[tPoint];
const empty: map[int, set[int]];
// Nobody needs this one.
const unused: float;

machine Worker {
    start state Init {
        on eAsk do (from: machine) {
            if (isHeavy(3) && this in members()) {
                send from, eTell, (from = this, weight = weight(limit, 1));
            }
        }
    }
}

machine Driver(count: int) {
    var workers: set[Worker];

    start state Init {
        entry {
            for (i in 0 ..< count) {
                workers += (new Worker());
            }
            define members() = workers;
            define owner() = this;
            define_weight(3);
            goto Rest;
        }
        exit {
            if (count > 2) {
                define color = RED;
            } else {
                define color = GREEN;
            }
        }
    }

    state Rest {
        entry {
            define name(c) = f"color {c} of {count}";
            define closest(p: tPoint) = if (points.isEmpty()) none else points[0];
            for (w in workers) {
                send w, eAsk, owner();
            }
        }
        on eTell do (m: (from: machine, weight: int)) {
            // `define` is an ordinary name everywhere else.
            var define: int;
            define = m.weight;
            print f"{define} {name(color)}";
        }
    }

    fun define_weight(extra: int) {
        define weight(n: int, scale) = n * scale + extra + count;
    }
}

spec Told(most: int) observes eTell {
    var left: map[int, set[int]];

    start state Init {
        entry {
            left = empty;
        }
        on eTell do (m: (from: machine, weight: int)) {
            assert m.weight <= most;
        }
    }
}

test tcOne(n: int in [1, 3]) {
    system { Worker, Driver };
    main Driver(n + limit);
    check Told(factorial(limit) * 10);
    define limit = n;
    define points = [(x = 1, y = 2), (x = 3, y = 4)];
    define empty = {};
    define factorial(k) = if (k <= 1) 1 else k * factorial(k - 1);
}

test tcTwo {
    system { Worker, Driver };
    define limit = 2;
    main Driver(limit);
    define points = [];
}
