//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// `option[T]`: `none`, values that become options, reading them, and `on idle`.

type Vote = (from: Node, term: int);

event eVote: Vote;
event eLeader: option[Node];
event eMaybe: option[int];
event ePair: (who: option[Node], n: int);
event eStop;

enum Color { RED, GREEN }
enum Other { RED, BLUE }

const NOBODY: option[int] = none;
const FIRST: option[int] = 1;
const PAIR: (a: option[int], b: option[string]) = (a = 1, b = none);

pure half(n: int): option[int] = if (n % 2 == 0) n / 2 else none;

fun find(all: seq[int], x: int): option[int] {
    for (n in all) {
        if (n == x) { return n; }
    }
    return none;
}

machine Node(peer: option[Node]) {
    var leader: option[Node];
    var term: option[int] = 3;
    var color: option[Color] = RED;
    var votes: map[Node, Vote];
    var all: seq[option[int]] = [none, 1, none];
    var tags: map[option[int], option[string]];

    start state Follower {
        entry {
            var x = half(3);
            var y: option[int] = if (x == none) 5 else x;
            var z = if (x == none) y else 4;
            leader = this;
            leader = none;
            term = find([1, 2], 2);
            tags[none] = "a";
            tags[4] = none;
            all.append(term);
            all.append(6);
            x = term.getOr(0) + term.value();
            assert x == 3 || 3 == x || none == x || x != none || x == NOBODY || x == FIRST;
            assert none in all && 1 in all && x in all && 4 in tags;
            assert color == RED || color == Color.GREEN;
            assert PAIR with (b = "x") != (a = none, b = "x");
            send this, eMaybe, 4;
            send this, eMaybe, none;
            send this, ePair, (who = this, n = 1);
            send this, ePair, (who = none, n = y.getOr(z.getOr(1)));
            new Node(none);
            new Node(this);
        }
        on eVote do (v: Vote) {
            votes[v.from] = v;
            if (var old = votes.get(this)) {
                send old.from, eStop;
            } else if (var l = leader) {
                send l, eStop;
            } else {
                leader = v.from;
            }
            if (var l = leader) send l, eLeader, l;
        }
        on eMaybe do (n) {
            switch (n) {
                case none { goto Waiting; }
                case 1, 2 { term = n; }
                default { }
            }
        }
        on eLeader do (l) { leader = l; }
        on ePair do (p) { leader = p.who; }
        on eStop do { }
        on idle goto Waiting;
    }

    state Waiting {
        entry {
            receive {
                case eStop { }
                case idle { leader = none; }
            }
        }
        on idle do { term = none; }
        ignore eStop, eLeader, eMaybe, ePair, eVote;
    }
}

machine Main {
    start state Go {
        entry { new Node(none); }
    }
}

invariant agree: forall (n: Node) :: n.term == none || n.term == 3 || n.term.getOr(1) > 0;
invariant voted: forall (n: Node, k: Node) :: n.votes.get(k) != none ==> k in n.votes;

test tc { system { Main, Node }; main Main; }
