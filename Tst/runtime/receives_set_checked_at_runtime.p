//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-message: event 'eInternal' is not in the receives set of target machine 'Server'
//@ verify-replay: true
//@ engines: bugfinding, pex, pex+bfs, pex+dpor

// `Server` receives only eRequest. A `machine` variable hides that from the compiler.

event eRequest;
event eInternal;

machine Server
receives eRequest;
{
    start state S {
        ignore eRequest, eInternal;
    }
}

machine Main {
    start state S {
        entry {
            var m: machine;
            m = new Server();
            send m, eRequest;
            send m, eInternal;
        }
    }
}

test tcReceives {
  system { Main, Server };
  main Main;
}
