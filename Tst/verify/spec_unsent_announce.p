//@ verify: fail
//@ check: skip
// An announcement is never `sent`, but it waits like a message does. `eDown` waits here after the
// first announcement, so the claim is false.
event eUp;
event eDown;
machine Main {
    start state S {
        entry {
            announce eUp;
            announce eDown;
        }
    }
}
spec W observes eUp, eDown {
    start state Even { on eUp goto Odd; }
    state Odd { on eDown goto Even; }
}
Theorem T { invariant none_waits: forall (e: eDown) :: !(unsent e); }
Proof { prove T; }
test tc [main=Main]: assert W in { Main };
