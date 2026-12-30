//@ verify: unsupported
//@ check: fail
// Lean would drop the arguments.
event e;
machine Main {
    start state S {
        entry {
            var a: string;
            var b: string;
            a = format("{0}", 1);
            b = format("{0}", 2);
            assert a == b;
        }
        ignore e;
    }
}
test tc [main=Main]: { Main };
