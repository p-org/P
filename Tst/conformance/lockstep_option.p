//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact, rust-emit

// Every engine agrees on options: in payloads, fields, collections and comparisons, with machines
// and records in them, and with a machine that is `null`.

event eOpt: option[int];
event eNode: option[machine];
event eText: string;
event eRow: (id: option[int], tag: option[string], rest: seq[option[int]]);
event eDeep: option[(a: int, b: option[int])];
event eStop;

enum Color { RED, GREEN }

fun half(n: int): option[int] {
    return if (n % 2 == 0) n / 2 else none;
}

machine Node [buffer = queue] {
    var parent: option[machine];
    var last: option[int] = 3;
    var none_yet: option[int] = none;
    var color: option[Color] = GREEN;
    var rows: map[option[int], option[string]] = {none: "n", 4: none};
    var names: map[int, Node];
    var missing: Node;

    entry (up: option[machine]) {
        parent = up;
        names[1] = this;
        names[2] = missing;
        if (var p = parent) {
            send p, eOpt, 1;
            send p, eOpt, last;
            send p, eOpt, none_yet;
            send p, eOpt, half(8);
            send p, eOpt, half(7);
            send p, eOpt, if (last == 3) none else last;
            send p, eNode, this;
            send p, eNode, none;
            send p, eNode, missing;
            send p, eNode, names.get(1);
            send p, eNode, names.get(2);
            send p, eNode, names.get(3);
            send p, eRow, (id = 1, tag = none, rest = [none, 5, last]);
            send p, eRow, (id = none, tag = "t", rest = []);
            send p, eDeep, (a = 1, b = none);
            send p, eDeep, (a = 1, b = 2);
            send p, eDeep, none;
            Compare();
            send p, eStop;
        }
    }
    on eOpt do (n) {
        if (var x = n) { last = x + last.getOr(100); } else { last = none; }
        rows[last] = f"{last.getOr(0)}";
    }
    on eNode do (n) {
        if (var x = n) { send x, eText, "for you"; }
        assert n == none || n != this;
    }
    on eRow do (r) {
        assert r == (id = r.id, tag = r.tag, rest = r.rest);
        last = r.id;
        for (x in r.rest) {
            if (var n = x) { last = n; }
        }
    }
    on eDeep do (d) {
        if (var x = d) {
            last = x.b;
            assert d == x && x == d;
        } else {
            assert d == none;
        }
    }
    on eText do (s) { }
    on eStop do {
        for (k, v in rows) {
            send this, eText, f"{k.getOr(-1)} {v.getOr("none")}";
        }
    }

    fun Compare() {
        var all: set[option[int]] = {3, none, 1, 2};
        var text = "";
        for (x in all) { text += f"{x.getOr(0)}"; }
        send this, eText, text;
        send this, eText, f"{none in all} {4 in all} {2 in all} {all == {none, 1, 2, 3}}";
        send this, eText, f"{color == RED} {color == GREEN} {color == none} {RED != color}";
        send this, eText, f"{last == 3} {3 != last} {last == none_yet} {last.value()}";
        send this, eText, f"{names.get(2) == none} {names.get(1) == this} {this == names.get(3)}";
        send this, eText, f"{rows.get(4, "x") == none} {rows.get(5, "x")  == "x"}";
    }
}

machine Main [buffer = queue] {
    entry {
        var root = new Node(none);
        new Node(root);
    }
}

test tcOptions { system { Main, Node }; main Main; }
