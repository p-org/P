//@ mode: check
//@ expect: bug(AssertionFailure)
//@ engines: bugfinding, pex, pex+dpor
//@ expect-message: Grows

// With both clients in the module, the spec sees the numbers of both. The first check still holds,
// and so does the driver's announcement, which the module does not send.
event eReq: (id: int, n: int);

machine Server {
    ignore eReq;
}

machine First(server: Server) {
    entry {
        send server, eReq, (id = 1, n = 1);
        send server, eReq, (id = 1, n = 2);
    }
}

machine Second(server: Server) {
    entry {
        send server, eReq, (id = 2, n = 1);
        send server, eReq, (id = 2, n = 2);
    }
}

machine Driver {
    entry {
        var server = new Server();
        new First(server);
        new Second(server);
        announce eReq, (id = 3, n = 0);
    }
}

spec Grows observes eReq {
    var last: int;

    on eReq do (r: (id: int, n: int)) {
        assert r.n > last;
        last = r.n;
    }
}

spec OnlyFrom(id: int) observes eReq {
    on eReq do (r: (id: int, n: int)) {
        assert r.id == id;
    }
}

module Clients = { First, Second };

test tcBoth {
    system union Clients, { Server };
    main Driver;
    check Grows, OnlyFrom(1) in { First };
    check Grows in Clients;
    check OnlyFrom(3) in { Driver };
}
