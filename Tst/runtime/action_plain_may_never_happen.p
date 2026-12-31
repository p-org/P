//@ mode: check
//@ buffer: queue=bug(Deadlock), perSender=bug(Deadlock), bag=bug(Deadlock)
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry, pex+scalarset
//@ expect-machine: Server
//@ expect-message: waiting in `receive` for eReq; the run may stop here, because a plain action never has to happen: `ask` of Client
//@ verify-replay: true

// The client can ask, but nothing says that it ever does. The run may end with the server waiting.

event eReq;

machine Server {
    start state S {
        entry {
            receive {
                case eReq: {}
            }
        }
    }
}

machine Client {
    var server: machine;
    var asked: bool;

    start state S {
        entry (s: machine) {
            server = s;
        }

        action ask when !asked {
            asked = true;
            send server, eReq;
        }
    }
}

machine Main {
    start state S {
        entry {
            new Client(new Server());
        }
    }
}

test tc [main = Main]: { Main, Server, Client };
