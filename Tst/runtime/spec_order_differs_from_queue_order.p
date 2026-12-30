//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: SameOrder
//@ expect-message: taken before the message that was sent first
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+dpor, pex+scalarset

// The specs see a send before the message reaches the queue. Another machine can send in
// between, so the order in which a spec sees two sends need not be the order of the queue.

event eReq: int;
event eTaken: int;

spec SameOrder observes eReq, eTaken {
    var pending: seq[int];

    start state S {
        on eReq do (id: int) {
            pending += (sizeof(pending), id);
        }
        on eTaken do (id: int) {
            assert pending[0] == id, "taken before the message that was sent first";
            pending -= (0);
        }
    }
}

machine Server {
    start state S {
        on eReq do (id: int) {
            announce eTaken, id;
        }
    }
}

machine Client {
    start state S {
        entry (arg: (server: machine, id: int)) {
            send arg.server, eReq, arg.id;
        }
    }
}

machine Main {
    start state S {
        entry {
            var s: machine;
            s = new Server();
            new Client((server = s, id = 1));
            new Client((server = s, id = 2));
        }
    }
}

test tcOrder [main=Main]: assert SameOrder in { Main, Server, Client };
