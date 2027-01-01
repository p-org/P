//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// A false 'assume' stops the machine there, after what it did before.

event eStep: (from: machine, n: int);
event eAck: int;

machine Worker {
    var last: int;

    start state Ready {
        on eStep do (p: (from: machine, n: int)) {
            send p.from, eAck, p.n;
            assume p.n > last, f"steps grow: {p.n} after {last}";
            last = p.n;
            send p.from, eAck, 0 - p.n;
        }
    }
}

machine Main {
    start state S {
        entry {
            var w: machine;
            w = new Worker();
            send w, eStep, (from = this, n = 1);
            send w, eStep, (from = this, n = 2);
            if (choose(2) != 1) {
                send w, eStep, (from = this, n = 2);
            }
        }
        on eAck do (n: int) { assert n >= -2; }
    }
}

test tcAssume {
  system { Main, Worker };
  main Main;
}
