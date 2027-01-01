//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ engines: bugfinding, pex, pex+exact, pex+symmetry

// `spin` is always possible, and a run may take it again and again. That starves neither the fair
// action, which stays possible, nor the message, nor the other machine.

event eTick;
event eOne;

spec AllHappen observes eOne {
    var n: int;

    start hot state Running {
        on eOne do {
            n = n + 1;
            if (n == 3) {
                goto Done;
            }
        }
    }

    cold state Done {}
}

machine Other {
    start state S {
        entry {
            announce eOne;
        }
    }
}

machine Main {
    var phase: bool;
    var once: bool;

    start state S {
        entry {
            new Other();
            send this, eTick;
        }

        action spin {
            phase = !phase;
        }

        fair action finish when !once {
            once = true;
            announce eOne;
        }

        on eTick do {
            announce eOne;
        }
    }
}

test tc {
  system { Main, Other };
  main Main;
  check AllHappen;
}
