//@ verify: pass
//@ check: pass
// `forall (e: eVote)` in an invariant ranges over the votes that were sent, not over every vote
// that could exist.
event eVote: (n: int);
machine Main {
    start state S {
        entry {
            send this, eVote, (n = 3,);
        }
        ignore eVote;
    }
}
theorem T { invariant positive: forall (e: eVote) :: e.n > 0; }
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
