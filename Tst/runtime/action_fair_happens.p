//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+bfs, pex+iddfs, pex+exact, pex+symmetry, pex+scalarset

// The same model as in action_plain_may_never_happen.p, but here the client asks sooner or later.

event eReq;

machine Server {
    start state S {
        entry {
            receive {
                case eReq {}
            }
        }
    }
}

machine Client(server: machine) {
    var asked: bool;

    start state S {
        entry {
        }

        fair action ask when !asked {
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

test tc {
  system { Main, Server, Client };
  main Main;
}
