//@ mode: lint
//@ verify-fmt: true

// Entry code that comes back to its own state is fine if it takes a message in every round. After
// an 'if' value, it did so only if both sides did, or the condition.
event eGo;

machine Main {
    start state OneSide { //~ WARN W0102
        entry {
            var n = if ($) Wait() else 2;
            if (n > 1) {
                goto OneSide;
            }
            goto OtherSide;
        }
    }

    state OtherSide { //~ WARN W0102
        entry {
            var n = if ($) 2 else Wait();
            if (n > 1) {
                goto OtherSide;
            }
            goto BothSides;
        }
    }

    state BothSides {
        entry {
            var n = if ($) Wait() else 2 * Wait();
            if (n > 1) {
                goto BothSides;
            }
            goto InTheCondition;
        }
    }

    state InTheCondition {
        entry {
            var n = if (Wait() == 1) 1 else 2;
            if (n > 1) {
                goto InTheCondition;
            }
            send this, eGo;
        }
        on eGo goto OneSide;
    }

    fun Wait(): int {
        send this, eGo;
        receive {
            case eGo: {}
        }
        return 1;
    }
}

test tcLoop {
    system { Main };
    main Main;
}
