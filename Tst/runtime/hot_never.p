//@ mode: check
//@ expect: not-reached
//@ expect-note: Spec Answered never became hot, so its liveness was not checked:
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact

// The client forgets to ask, so the spec never waits for an answer. Nothing goes wrong, but this
// says nothing about whether a client gets an answer.
event eAsk: Client;
event eAnswer;
event eHello;

machine Client(server: Server) {
    start state S {
        entry {
            send server, eHello;
            if (false) {
                send server, eAsk, this;
            }
        }
        ignore eAnswer;
    }
}

machine Server {
    start state S {
        on eAsk do (client) {
            send client, eAnswer;
        }
        ignore eHello;
    }
}

machine Driver {
    start state S {
        entry {
            new Client(new Server());
        }
    }
}

spec Answered observes eAsk, eAnswer, eHello {
    start state Quiet {
        on eAsk goto Waits;
        ignore eAnswer, eHello;
    }

    hot state Waits {
        on eAnswer goto Quiet;
        ignore eAsk, eHello;
    }
}

test tcAnswered {
    system { Client, Server };
    main Driver;
    check Answered;
}
