//@ mode: check
//@ expect: pass
//@ engines: pex

// `$$` is a coin (SEMANTICS 8.4). A run in which it loses every message to one server and none to
// the other gives each result infinitely often, but it has probability 0, so it is no bug.
event eTo: int;
event eGot: int;
event eTick;

spec BothServed observes eTo, eGot {
    var got: set[int];

    start hot state Waiting {
        on eGot do (i: int) {
            got.add(i);
            if (got.size() == 2) {
                goto Done;
            }
        }
        ignore eTo;
    }

    cold state Done {
        ignore eTo, eGot;
    }
}

machine Main {
    var next: int;

    start state S {
        entry {
            send this, eTick;
        }
        on eTick do {
            announce eTo, next;
            if ($$) {
                announce eGot, next;
            }
            next = 1 - next;
            send this, eTick;
        }
    }
}

test tc {
  system { Main };
  main Main;
  check BothServed;
}
