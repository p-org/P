//@ verify: fail
//@ check: fail
// The message is not part of the model, but computing it fails.
event e;
machine Main {
    start state S {
        entry {
            var s: seq[int];
            print format("{0}", s[2]);
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
