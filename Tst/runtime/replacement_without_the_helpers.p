//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+exact

// The abstract server has no store, so it never takes what the store would send.
event eRead: Server;
event eValue: int;
event eGet: Client;
event eAnswer: int;

machine Store {
    on eRead do (server: Server) {
        send server, eValue, 7;
    }
}

machine Server {
    var store: Store;

    entry {
        store = new Store();
    }
    on eGet do (client: Client) {
        send store, eRead, this;
        receive {
            case eValue (value: int) {
                send client, eAnswer, value;
            }
        }
    }
}

machine AbstractServer {
    on eGet do (client: Client) {
        send client, eAnswer, choose(3) + 5;
    }
}

machine Client(server: Server) {
    entry {
        send server, eGet, this;
    }
    on eAnswer do (value: int) {
        assert value >= 5;
    }
}

machine Main {
    entry {
        new Client(new Server());
    }
}

spec Answered observes eGet, eAnswer {
    start cold state Done {
        on eGet goto Waiting;
    }
    hot state Waiting {
        on eAnswer goto Done;
    }
}

module System = { Main, Client, Server, Store };

test tcReal {
    system System;
    main Main;
    check Answered;
}

test tcAbstract {
    system replace Server with AbstractServer in System;
    main Main;
    check Answered;
}
