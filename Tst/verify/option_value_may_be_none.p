//@ verify: fail
//@ check: fail

// Nothing says that the option holds a value.

event eAsk: option[int];

machine Node {
    var last: int;

    on eAsk do (n) {
        last = n.value();
    }
}

machine Main {
    entry {
        send new Node(), eAsk, none;
    }
    ignore eAsk;
}

test tc {
    system { Main, Node };
    main Main;
}
