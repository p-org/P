//@ mode: check
//@ expect: bug(UnhandledEvent)
//@ engines: bugfinding, pex, rust-emit

// The type of the target does not say that this is a server, so only a run finds the mistake.
event eReq;
event eStop;

machine Server {
    ignore eReq, eStop;
}

machine Deaf {
    ignore eReq;
}

machine Main {
    entry {
        var nodes: seq[machine];
        nodes.append(new Server());
        send nodes[0], eReq;
        send nodes[0], eStop;
    }
}

test tcDeaf {
    system replace Server with Deaf in { Main, Server };
    main Main;
}
