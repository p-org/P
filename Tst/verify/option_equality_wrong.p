//@ verify: fail
//@ check: skip

// After `eReset`, `best` is `none` again.

event eAsk: int;
event eReset;

machine Node {
    var best: option[int] = 3;

    on eAsk do (n) {
        best = n;
    }
    on eReset do {
        best = none;
    }
}

machine Main {
    entry {
        var n = new Node();
        send n, eAsk, 3;
        send n, eReset;
    }
    ignore eAsk, eReset;
}

invariant kept: forall (n: Node) :: n.best != none;

test tc {
    system { Main, Node };
    main Main;
}
