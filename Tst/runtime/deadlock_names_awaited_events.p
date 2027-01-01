//@ mode: check
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=bug(Deadlock), perSender=bug(Deadlock), bag=bug(Deadlock)
//@ expect-machine: Client
//@ expect-state: Waiting
//@ expect-message: is stuck in state 'Waiting', waiting in `receive` for eGranted, eDenied or eStopped
//@ schedules: 5
//@ verify-replay: true
//@ verify-shrink: true

// The server never answers, so the client waits for ever. The report says for what.
event eAsk: machine;
event eGranted;
event eDenied;
event eStopped;

machine Main {
    start state Init {
        entry {
            var server: machine;
            server = new Server();
            new Client(server);
        }
    }
}

machine Server {
    start state Serve {
        ignore eAsk;
    }
}

machine Client(server: machine) {
    start state Waiting {
        entry {
            send server, eAsk, this;
            receive {
                case eGranted, eDenied { }
                case eStopped { }
            }
        }
    }
}

test tcDeadlock {
  system { Main, Server, Client };
  main Main;
}
