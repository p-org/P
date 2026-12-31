//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact, rust-emit

// Every engine sends the same messages for a `send all`: over a set, over a sequence, with an event
// in a variable, to nobody, and with values that must be computed once.

event eJoin: machine;
event eStart: int;
event eNews: (from: machine, round: int, text: string);
event eTick;
event eSeen: int;

machine Hub [buffer = queue] {
    var members: set[machine];
    var order: seq[machine];
    var rounds: int;
    var by_round: map[int, set[machine]];

    ignore eNews, eSeen;

    entry {
        order = [this];
        by_round[1] = {this};
    }
    on eJoin do (member) {
        members.add(member);
        order.append(member);
        by_round[sizeof(order)] = members;
        send all by_round[sizeof(order)], eTick;
    }
    on eStart do (n) {
        var held: event = eTick;
        send all members, eNews, (from = this, round = Next(), text = f"to all {sizeof(members)}");
        send all order, eNews, (from = this, round = rounds, text = "in order");
        for (round, group in by_round) {
            if (round != n) {
                send all group, eSeen, round;
            }
        }
        send all {}, eSeen, Next();
        send all [order.last(), order.first(), this], held;
        send all if (n > 1) order else [], eSeen, rounds;
        members = {};
        send all members, eTick;
    }
    on eTick do {
        rounds += 10;
    }

    fun Next(): int {
        rounds += 1;
        return rounds;
    }
}

machine Member [buffer = queue] {
    var hub: machine;
    var heard: seq[string];
    var ticks: int;

    entry (h: machine) {
        hub = h;
        send hub, eJoin, this;
    }
    on eNews do (news) {
        heard.append(f"{news.round} {news.text}");
        assert news.round > 0;
    }
    on eTick do {
        ticks += 1;
    }
    on eSeen do (n) {
        assert n > 0;
    }
}

machine Main [buffer = queue] {
    entry {
        var hub = new Hub();
        new Member(hub);
        new Member(hub);
        send hub, eStart, 2;
    }
}

test tcSendAll { system { Main, Hub, Member }; main Main; }
