//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// Emitted Rust and the VM both run the exit code of the state in which a machine halts.

event eStep: int;
event eStop;
event eLeft: int;

machine Counter {
    var total: int;
    var left: int;

    start state Ready {
        on eStep do (n: int) {
            total = total + n;
        }
        on eStop do {
            raise halt;
        }
        exit {
            left = total;
            announce eLeft, total;
        }
    }
}

machine Main {
    start state S {
        entry {
            var c: Counter;
            c = new Counter();
            send c, eStep, 2;
            send c, eStep, 3;
            send c, eStop;
            send c, eStep, 4;
        }
    }
}

test tcHalt {
  system { Main, Counter };
  main Main;
}
