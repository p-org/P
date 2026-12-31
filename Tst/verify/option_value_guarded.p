//@ verify: pass
//@ check: pass

// `value()` cannot fail after a look at the option.

event eAsk: option[int];

machine Node {
    var last: option[int];

    on eAsk do (n) {
        var x = 0;
        if (n != none) {
            x = n.value();
        }
        if (var y = n) {
            last = y;
        }
        assert n == none || last != none;
    }
}

machine Main {
    entry {
        var n = new Node();
        send n, eAsk, 1;
        send n, eAsk, none;
    }
    ignore eAsk;
}

test tc {
    system { Main, Node };
    main Main;
}
