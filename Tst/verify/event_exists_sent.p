//@ verify: fail
//@ check: skip
// `exists (e: eVote)` needs a vote that was sent. None is.
event eVote: (n: int);
machine Main {
    start state S {
        ignore eVote;
    }
}
Theorem T { invariant some_vote: exists (e: eVote) :: e.n == 3; }
Proof { prove T; }
test tc [main=Main]: { Main };
