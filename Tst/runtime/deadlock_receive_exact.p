//@ mode: check
//@ expect: bug(Deadlock)
//@ engines: bugfinding, pex, pex+bfs

event eWakeup: int;

machine Main {
    var got: int;

    start state Blocked {
        entry {
            receive {
                case eWakeup (v: int) {
                    got = v;
                }
            }
        }
    }
}

test tcDeadlockReceive {
  system { Main };
  main Main;
}
