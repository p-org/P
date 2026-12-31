//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor

// The same model with the machine itself, and with a machine that 'replace' puts back.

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

test tcOriginal {
    system replace Server with Server in replace Server with WrongServer in Servers;
    main Driver;
    check AtMost(5) in Servers;
}
