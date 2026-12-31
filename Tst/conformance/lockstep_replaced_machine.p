//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+bfs, pex+iddfs, pex+exact, rust-emit

// 'new Server(...)' creates a 'Doubler' in every engine, and all searches run the spec only for what
// the module 'Servers' sends.
event eReq: (from: machine, n: int);
event eResp: int;

machine Server(offset: int) [buffer = queue] {
    on eReq do (r: (from: machine, n: int)) {
        send r.from, eResp, r.n + offset;
    }
}

machine Doubler(offset: int) [buffer = queue] {
    var served: int;

    on eReq do (r: (from: machine, n: int)) {
        served = served + 1;
        send r.from, eResp, 2 * r.n + offset;
    }
}

machine Client(n: int) [buffer = queue] {
    var total: int;

    entry {
        var server: Server;
        server = new Server(offset = n);
        send server, eReq, (from = this, n = n);
        send server, eReq, (from = this, n = n + 1);
    }
    on eResp do (n: int) {
        total = total + n;
    }
}

machine Driver [buffer = queue] {
    entry {
        new Client(1);
        new Client(2);
        announce eResp, 0;
    }
}

// 2 * 1 + 1, 2 * 2 + 1, 2 * 2 + 2, 2 * 3 + 2
spec Doubled observes eResp {
    on eResp do (n: int) {
        assert n in [3, 5, 6, 8], format("got {0}", n);
    }
}

module Servers = { Server };

test tcReplaced {
    system union { Client }, replace Server with Doubler in Servers;
    main Driver;
    check Doubled in Servers;
}
