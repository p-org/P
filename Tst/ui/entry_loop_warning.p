//@ mode: lint

// Entry code that can lead back to its own state without a `receive` on the way (W0102).

event eGo;
event eAgain;
event eOther;

machine Main {
    var n: int;

    start state Init {
        entry {
            send this, eGo;
        }
        on eGo goto Direct;
    }

    state Direct { //~ WARN W0102
        entry {
            n = n + 1;
            if (n < 10) {
                goto Direct;
            }
            goto ThroughRaise;
        }
    }

    state ThroughRaise { //~ WARN W0102
        entry {
            n = n - 1;
            if (n > 0) {
                raise eAgain;
            }
            goto ThroughFunction;
        }
        on eAgain goto ThroughRaise;
    }

    state ThroughFunction { //~ WARN W0102
        entry {
            back();
        }
    }

    fun back() {
        if ($) {
            goto ThroughFunction;
        }
        goto TakesAMessage;
    }

    // The machine takes a message in every round.
    state TakesAMessage {
        entry {
            send this, eOther;
            receive {
                case eOther {}
            }
            if ($) {
                goto ThroughAnyEvent;
            }
            goto TakesAMessage;
        }
    }

    // Any handler may run, since the event is known only at run time.
    state ThroughAnyEvent { //~ WARN W0102
        entry {
            var e: event;
            e = eAgain;
            raise e;
        }
        on eAgain goto Done;
        on eOther goto ThroughAnyEvent;
    }

    state Done {}
}

test tcLoops {
  system { Main };
  main Main;
}
