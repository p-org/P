//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor

// A machine that stands in for another is of the other's type: it can be sent as a 'Server', and
// cast back to one. The module can still have the replacing machine under its own name.
event eReq: int;
event eAny: machine;
event eServer: Server;
event eGot: int;

machine Server(offset: int) {
    entry {
        assert false, "nothing creates this one";
    }
    ignore eReq;
}

machine Fake(offset: int) {
    entry {
        announce eAny, this;
    }
    on eReq do (n: int) {
        announce eGot, n + offset;
    }
}

machine Driver {
    entry {
        var both: seq[machine] = [new Server(5), new Fake(5)];
        var server: Server = both[0] as Server;
        send server, eReq, 1;
        announce eServer, server;
        send both[1] as Fake, eReq, 1;
    }
}

spec AlwaysSix observes eGot {
    on eGot do (n: int) {
        assert n == 6, format("got {0}", n);
    }
}

// Two machines, whether they name themselves or are named as a 'Server'.
spec TwoMachines observes eAny, eServer {
    var seen: set[machine];

    on eAny do (m: machine) {
        seen += (m);
        assert sizeof(seen) <= 2;
    }
    on eServer do (s: Server) {
        seen += (s as machine);
        assert sizeof(seen) <= 2;
    }
}

test tcReplaced {
    system replace Server with Fake in { Driver, Server, Fake };
    main Driver;
    check AlwaysSix, TwoMachines in { Driver, Server };
}
