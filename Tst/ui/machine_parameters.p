//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// `new` gives a machine its parameters: read-only fields that all its code can use.

type Address = (host: int, port: int);

enum Role { LEADER, FOLLOWER }

event eJoin: machine;
event eTick;

machine Node(id: int, role: Role, at: Address, peers: set[machine], parent: machine) [buffer = queue] receives eTick; sends eJoin; {
    var seen: int;

    start state Running {
        entry {
            if (role == LEADER) {
                send parent, eJoin, this;
            }
        }
        on eTick do {
            seen = seen + id + at.port + sizeof(peers);
        }
        fair action join when seen > id && role == FOLLOWER {
            seen = 0;
            send parent, eJoin, this;
        }
    }
}

// One parameter, and handlers directly in the body.
machine Counter(limit: int) {
    var n: int;

    on eTick do {
        n = n + 1;
        assert n <= limit, format("more than {0}", limit);
    }
}

machine Main {
    var peers: set[machine];

    start state S {
        entry {
            var node: Node;
            // In order, or all with names, also in another order if they only read.
            node = new Node(1, LEADER, (host = 1, port = 2), peers, this);
            peers += (node);
            new Node(id = 2, role = FOLLOWER, at = (host = 1, port = 3), peers = peers, parent = this);
            node = new Node(peers = peers, parent = this, at = (host = 1, port = 4), role = FOLLOWER, id = 3);
            // In order, an argument can do anything.
            node = new Node(id = choose(3), role = Next(LEADER), at = (host = 1, port = 4), peers = peers, parent = new Main2());
            new Counter(3);
            new Counter(limit = 4);
        }
        on eJoin do (n: machine) {
            send n, eTick;
        }
    }

    fun Next(role: Role): Role {
        return role;
    }
}

machine Main2 {
    ignore eJoin;
}

test tc [main = Main]: { Main, Main2, Node, Counter };
