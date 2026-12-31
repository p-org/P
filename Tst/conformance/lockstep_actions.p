//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// The host of generated Rust asks which actions are possible, and starts one. After every message,
// this test asks both engines and starts the same action in both.

event eAdd: int;
event eShut;
event eTotal: int;

machine Counter {
    var parent: machine;
    var items: seq[int];
    var total: int;
    var rounds: int;

    start state Open {
        entry (p: machine) {
            parent = p;
        }

        on eAdd do (n: int) {
            items += (sizeof(items), n);
        }

        on eShut goto Shut;

        action sumFirst when sizeof(items) > 0 {
            total = total + items[0];
            items -= 0;
            if (total > 10) {
                raise eAdd, 0 - total;
            }
        }

        fair action report when total != 0 && Few() {
            rounds = rounds + 1;
            send parent, eTotal, total;
            if (rounds == 2) {
                goto Shut;
            }
        }

        exit {
            send parent, eTotal, 0 - 1;
        }
    }

    state Shut {
        ignore eAdd, eShut;

        action again when rounds < 5 {
            rounds = rounds + 1;
            goto Shut;
        }

        action stop when rounds >= 5 {
            raise halt;
        }
    }

    fun Few(): bool {
        return rounds < 3;
    }
}

machine Main {
    start state S {
        entry {
            var c: machine;
            c = new Counter(this);
            send c, eAdd, 3;
            send c, eAdd, 4;
            send c, eAdd, 5;
            send c, eShut;
            send c, eAdd, 6;
            send c, eAdd, 6;
            send c, eAdd, 6;
            send c, eAdd, 6;
            send c, eAdd, 6;
        }

        on eTotal do (n: int) {
            assert n != 0;
        }
    }
}

test tc [main = Main]: { Main, Counter };
