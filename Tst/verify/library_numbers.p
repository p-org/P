//@ verify: pass
//@ check: pass

// `min`, `max` and `abs` in handlers, a spec and invariants.

event eSet: int;

machine Node {
    var top: int;
    var least: int;
    var size: int;

    on eSet do (n) {
        top = max(top, n);
        least = min(least, n, 0);
        size = abs(n);
        assert top >= n && least <= n && size >= 0 && (size == n || size == -n);
    }
}

machine Main {
    entry {
        var n = new Node();
        send n, eSet, 5;
        send n, eSet, -7;
    }
    ignore eSet;
}

spec Farthest observes eSet {
    var far: int;

    on eSet do (n) {
        far = max(far, abs(n));
        assert far >= n && far >= -n;
    }
}

invariant order: forall (n: Node) :: n.least <= n.top && n.top == max(n.top, 0) && min(n.least, 0) == n.least;
invariant size: forall (n: Node) :: abs(n.size) == n.size;
invariant far: Farthest.far >= 0;

test tc {
    system { Main, Node };
    main Main;
    check Farthest;
}
