//@ mode: check
//@ expect: bug(AssertionFailure)
//@ expect-machine: Server
//@ expect-state: Check
//@ expect-message: invariant violated in Server.Check
//@ verify-replay: true
//@ verify-shrink: true
//@ engines: bugfinding, pex, pex+bfs, pex+dpor

event ePrepare: int;
event eTrigger: int;

machine Server {
    var armed: int;

    start state Idle {
        on ePrepare do (v: int) {
            armed = v;
            goto Check;
        }
    }

    state Check {
        on eTrigger do (v: int) {
            assert armed != v, "invariant violated in Server.Check";
        }
    }
}

machine Main {
    start state Boot {
        entry {
            var s: Server;
            s = new Server();
            send s, ePrepare, 7;
            send s, eTrigger, 7;
        }
    }
}

test tcAssertExact {
  system { Main, Server };
  main Main;
}
