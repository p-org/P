//@ verify: fail
//@ check: skip
// `exists (e: eVote)` needs a vote that was sent. None is.
event eVote: (n: int);
machine Main {
    start state S {
        ignore eVote;
    }
}
theorem T { invariant some_vote: exists (e: eVote) :: e.n == 3; }
proof { prove T; }
test tc {
  system { Main };
  main Main;
}
