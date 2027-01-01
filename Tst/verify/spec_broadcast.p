//@ verify: pass
//@ check: pass
// A loop that sends an observed event: `W` sees the messages one at a time.
event eBegin; event eVote: int;

machine Sink { start state S { ignore eBegin, eVote; } }
machine Main { start state S { entry {
    var s: machine; var all: set[machine];
    s = new Sink();
    all.add(s);
    send s, eBegin;
    for (t in all) invariant votes: forall new (e: event) :: e is eVote; { send t, eVote, 7; }
} ignore eBegin, eVote; } }
spec W observes eBegin, eVote { var begun: bool; var votes: int; start state S {
    on eBegin do { begun = true; }
    on eVote do (v: int) { votes = votes + 1; assert votes > 0; } } }

invariant count: W.votes >= 0;

test tc {
  system { Main, Sink };
  main Main;
  check W;
}
