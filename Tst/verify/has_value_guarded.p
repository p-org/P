//@ verify: pass
//@ check: pass --invariants

// Every lookup is only evaluated where it has a value.

event eAdd: int;

machine Node {
    var votes: map[int, bool];
    var log: seq[int];
    var n: int;

    on eAdd do (k) {
        votes[k] = true;
        log.append(k);
        n = n + 1;
    }
}

machine Main {
    entry {
        var node = new Node();
        send node, eAdd, 3;
        send node, eAdd, 12;
    }
    ignore eAdd;
}

pure voted(m: Node, k: int): bool = k in m.votes && m.votes[k];
pure at(s: seq[int], i: int): int = s[i];

invariant implied: forall (m: Node, k: int) :: k in m.votes ==> m.votes[k];

invariant either: forall (m: Node, k: int) :: !(k in m.votes) || m.votes[k];

invariant chosen: forall (m: Node, k: int) :: if (k in m.votes) m.votes[k] else true;

invariant together: forall (m: Node, k: int) :: k in m.votes && k > 0 ==> k > 0 && m.votes[k];

invariant negated: forall (m: Node, k: int) :: !(k in m.votes && !m.votes[k]);

invariant entries: forall (m: Node) :: forall (k in m.votes) :: m.votes[k];

invariant pairs: forall (m: Node) :: forall (k, v in m.votes) :: m.votes[k] == v;

invariant built: forall (m: Node) :: {k for k in m.votes if !m.votes[k]} == {};

invariant none: forall (m: Node) :: !exists (k in m.votes) :: !m.votes[k];

invariant called: forall (m: Node, k: int) :: k in {3, 12, 40} ==> voted(m, k) == k in m.votes;

invariant places: forall (m: Node, i: int) :: 0 <= i && i < m.log.size() ==> m.log[i] == at(m.log, i);

invariant quotient: forall (m: Node) :: m.n != 0 ==> 10 / m.n == 10 / m.n;

test tc {
    system { Main, Node };
    main Main;
}
