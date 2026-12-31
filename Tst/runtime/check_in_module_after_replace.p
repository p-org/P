//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+dpor
//@ expect-message: AtMost

// 'replace' puts another machine behind the name 'Server'. 'new Server(...)' creates it, with the
// same parameters, and a spec that watches the module of 'Server' watches it.
event eReq: int;
event eResp: int;

machine Server(offset: int) {
    on eReq do (n: int) {
        announce eResp, n;
    }
}

machine WrongServer(offset: int) {
    on eReq do (n: int) {
        announce eResp, n + offset;
    }
}

machine Driver {
    entry {
        send new Server(5), eReq, 1;
        announce eResp, 100;
    }
}

spec AtMost(most: int) observes eResp {
    on eResp do (n: int) {
        assert n <= most;
    }
}

module Servers = { Server };

test tcReplaced {
    system replace Server with WrongServer in Servers;
    main Driver;
    check AtMost(5) in Servers;
}
