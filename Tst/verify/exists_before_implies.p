//@ verify: fail
//@ check: skip
// False: 5 is an integer. Without the parentheses in Lean this would say that some `i` is not 5.
event eGo: (n: int);
machine Main {
    start state S {
        entry {
            send this, eGo, (n = 5,);
        }
        ignore eGo;
    }
}
theorem T { invariant wrong: (exists (i: int) :: i == 5) ==> false; }
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
