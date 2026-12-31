//@ verify: pass
//@ check: pass

// Every call makes sure that the function works.

event ePut: (votes: map[int, bool], n: int);

pure vote(votes: map[int, bool], p: int): bool = votes[p];
pure share(n: int): int = if (n == 0) 0 else 10 / n;
pure voted(votes: map[int, bool], p: int): bool = p in votes && vote(votes, p);

machine Main {
    var yes: bool;
    var x: int;

    entry {
        send this, ePut, (votes = {1: true}, n = 0);
    }

    on ePut do (e) {
        yes = e.n in e.votes && vote(e.votes, e.n);
        if (7 in e.votes) {
            yes = vote(e.votes, 7);
        }
        yes = voted(e.votes, 3);
        x = share(e.n);
    }
}

spec Votes observes ePut {
    var yes: bool;

    on ePut do (e) {
        yes = voted(e.votes, 3);
        yes = 1 in e.votes && vote(e.votes, 1);
    }
}

test tc {
    system { Main };
    main Main;
    check Votes;
}
