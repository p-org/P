//@ verify: unsupported
//@ check: pass

// PLean has no step for a machine that has no message.

event ePing;

machine Main {
    var is_retry: bool;

    entry {
        send this, ePing;
    }
    on ePing do {}
    on idle do {
        if (!is_retry) {
            send this, ePing;
        }
        is_retry = true;
    }
}

test tc {
    system { Main };
    main Main;
}
