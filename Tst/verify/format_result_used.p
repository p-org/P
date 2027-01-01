//@ verify: unsupported
//@ check: fail
// Lean would drop the arguments.
event e;
machine Main {
    start state S {
        entry {
            var a: string;
            var b: string;
            a = f"{1}";
            b = f"{2}";
            assert a == b;
        }
        ignore e;
    }
}
test tc {
  system { Main };
  main Main;
}
