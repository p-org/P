//@ verify: fail
//@ check: fail

// `top` starts at 0, so it is not the largest number that arrived.

event eSet: int;

machine Node {
    var top: int;

    on eSet do (n) {
        top = max(top, n);
        assert top == n || top > n + 1;
    }
}

machine Main {
    entry {
        var n = new Node();
        send n, eSet, -1;
    }
    ignore eSet;
}

test tc {
    system { Main, Node };
    main Main;
}
