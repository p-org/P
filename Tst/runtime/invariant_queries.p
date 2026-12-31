//@ mode: check
//@ flags: --invariants
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact
//@ buffer: queue=pass, perSender=pass, bag=pass
//@ expect-property: invariant elements: held
//@ expect-property: invariant entries: held
//@ expect-property: invariant numbers: held
//@ expect-property: invariant built: held
//@ expect-property: invariant quorum: held
//@ expect-property: invariant machines: held
//@ expect-property: invariant messages: held
//@ expect-property: invariant limits: held
//@ expect-property: invariant events: held
//@ expect-property: reachable decided: reached

// `forall (x in s)`, `exists (x in s)` and collections built with `for` mean the same in an
// invariant as in a handler.

event eAsk: Main;
event eVote: (who: Voter, yes: bool);
event eClosed;

machine Voter(id: int) {
    on eAsk do (m) {
        send m, eVote, (who = this, yes = id != 2);
    }
}

machine Main {
    var voters: set[Voter];
    var votes: map[Voter, bool];
    var log: seq[int];
    var won: bool;
    var kinds: seq[event];

    entry {
        voters = {new Voter(1), new Voter(2), new Voter(3)};
        kinds = [eAsk, eVote];
        send all voters, eAsk, this;
    }
    on eVote do (v) {
        votes[v.who] = v.yes;
        log = log + [votes.size()];
        won = 2 * {w for w in voters if votes.get(w, false)}.size() > voters.size();
    }
}

pure yes(m: Main): set[Voter] = {v for v, y in m.votes if y};
pure majority(m: Main, q: set[Voter]): bool = 2 * q.size() > m.voters.size();

invariant elements: forall (m: Main) :: (forall (x in m.log) :: x > 0 && x <= 3) && !exists (x in m.log) :: x == 9;
invariant entries: forall (m: Main) :: (forall (v, y in m.votes) :: m.votes[v] == y && v in m.voters) && ((exists (v, y in m.votes) :: !y) ==> m.log != []);
invariant numbers: forall (m: Main) :: forall (i in 0 ..< m.log.size()) :: m.log[i] == i + 1;
invariant built: forall (m: Main) :: [x - 1 for x in m.log] == [i for i in 0 ..< m.votes.size()] && {x for x in m.log if x > 1}.size() == max(0, m.log.size() - 1) && [x for x in m.log if x > 1] == (if (m.log == []) [] else m.log.slice(1, m.log.size()));
invariant quorum: forall (m: Main) :: m.won == majority(m, yes(m));
invariant machines: forall (m: Main) :: (forall (v in m.voters) :: 1 <= v.id && v.id < 4) && {v.id for v in m.voters}.sum() in {0, 6};
invariant messages: forall (e: eVote) :: received(e) ==> exists (m: Main) :: exists (v in m.votes) :: v == e.who;
invariant limits: forall (m: Main, n: int) :: (exists (x in m.log) :: x + 1 == n) ==> 2 <= n && n < 5;
invariant events: forall (m: Main) :: (forall (e in m.kinds) :: e is eAsk || e == eVote) && !exists (e in m.kinds) :: e is eClosed;
reachable decided: exists (m: Main) :: m.won && {v for v, y in m.votes if !y} != {};

test tc {
    system { Main, Voter };
    main Main;
}
