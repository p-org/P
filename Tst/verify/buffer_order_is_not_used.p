//@ verify: fail
//@ check: pass
// The disk takes `eWrite` before `eRead`, because its buffer keeps the order. The proof allows any
// order, so it cannot show this.
event eWrite: int;
event eRead;

machine Disk [buffer = queue] {
    var value: int;

    start state S {
        on eWrite do (n: int) {
            value = n;
        }
        on eRead do {
            assert value == 1;
        }
    }
}

machine Main {
    start state S {
        entry {
            var d: machine;
            d = new Disk();
            send d, eWrite, 1;
            send d, eRead;
        }
    }
}

test tc {
  system { Main, Disk };
  main Main;
}
