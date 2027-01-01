//@ verify: fail
//@ check: pass
// The votes are sent with 1 and 2, so two sent votes can differ.
event eVote: (n: int);
machine Main {
    start state S {
        entry {
            send this, eVote, (n = 1,);
            send this, eVote, (n = 2,);
        }
        ignore eVote;
    }
}
theorem T { invariant same: forall (a: eVote) :: forall (b: eVote) :: a.n == b.n; }
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
