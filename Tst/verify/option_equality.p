//@ verify: pass
//@ check: pass

// Options in fields, maps and functions, compared with `none` and with values.

event eAsk: (cand: machine, term: int);
event eVoted: int;

machine Node {
    var voted: option[int] = none;
    var last: option[int];
    var rows: map[int, option[int]];
    var ages: map[int, int];

    on eAsk do (r) {
        if (voted == none) {
            voted = 7;
            ages[1] = 30;
        }
        last = if (r.term % 2 == 0) 0 else none;
        rows[2] = none;
        rows[3] = 4;
        assert rows[2] == none && rows[3] == 4 && rows[3] != none;
        assert ages.get(1) == none || 1 in ages;
        ages[5] = 6;
        assert ages.get(5) == 6;
        send r.cand, eVoted, 7;
    }
    ignore eVoted;
}

machine Main {
    entry {
        var n = new Node();
        send n, eAsk, (cand = n, term = 3);
        send n, eAsk, (cand = n, term = 4);
    }
}

invariant voted: forall (n: Node) :: n.voted == none || n.voted == 7;
invariant both: forall (n: Node) :: n.voted == none <==> n.ages.get(1) == none;
invariant last: forall (n: Node) :: n.last != none ==> n.last == 0;
invariant sent_votes: forall (e: eVoted) :: sent e || unsent e ==> e.payload == 7;
invariant to_nodes: forall (e: eVoted, m: machine) :: (sent e || unsent e) && e targets m ==> m is Node;
invariant candidates: forall (e: eAsk) :: sent e || unsent e ==> e.cand is Node;
invariant asks: forall (e: eAsk, m: machine) :: (sent e || unsent e) && e targets m ==> m is Node;

test tc {
    system { Main, Node };
    main Main;
}
