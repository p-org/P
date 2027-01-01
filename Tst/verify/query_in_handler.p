//@ verify: pass
//@ check: pass

// Queries in a handler: a proof goes through the elements as `p check` does.

event ePut: (names: set[int], votes: map[int, bool], log: seq[int]);

pure isYes(votes: map[int, bool], p: int): bool = p in votes && votes[p];

machine Node {
    var members: set[int];
    var votes: map[int, bool];
    var yes: set[int];
    var some: bool;

    on ePut do (e) {
        members = e.names;
        votes = e.votes;
        if (forall (p in members) :: p in votes) {
            // Every key is there, so no lookup fails.
            yes = {p for p in members if votes[p]};
            assert forall (p in yes) :: p in members;
        } else {
            assert exists (p in members) :: !(p in votes);
        }
        some = exists (p in members) :: isYes(votes, p);
        some = forall (i in 0 ..< e.log.size()) :: e.log[i] > 0;
        assert !exists (i in 0 ..< 3) :: i == 5;
        if (forall (x in e.log) :: x > 1) {
            assert !(1 in e.log);
        }
        yes = {i for i in 0 ..< 4 if i != 2};
        assert 3 in yes && !(2 in yes);
        yes = {k for k in votes};
        assert forall (k in votes) :: k in yes;
        yes = {k for k in votes.keys() if k > 0};
        assert forall (k in votes) :: k > 0 ==> k in yes;
    }
}

machine Main {
    entry {
        var n = new Node();
        send n, ePut, (names = {1, 2}, votes = {1: true, 2: false}, log = [2, 3]);
        send n, ePut, (names = {1, 2}, votes = {2: true}, log = [1, 0]);
    }
    ignore ePut;
}

test tc {
    system { Main, Node };
    main Main;
}
