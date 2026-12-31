//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+bfs, pex+iddfs, pex+exact, rust-emit

// Every engine computes the same side of an 'if', the same record for a 'with' and the same text.
enum Color { RED, GREEN }

type tItem = (name: string, color: Color, sizes: seq[int], at: (x: int, y: int));

const EMPTY: tItem = (name = "none", color = RED, sizes = [], at = (x = 0, y = 0));

const LOOSE: (key: int, value: any) = (key = 1, value = 2);
const TEXT = LOOSE with (value = "two");
const FLAG = TEXT with (value = true, key = LOOSE.key + 1);

event eReq: (from: machine, n: int);
event eResp: (item: tItem, text: string, extra: any);

machine Server [buffer = queue] {
    var item: tItem;
    var calls: int;
    var sums: map[int, int];

    on eReq do (r) {
        item = if (calls == 0) EMPTY with (at = EMPTY.at with (x = r.n)) else item with (name = f"{item.name}/{Count()} {r.n}", color = if (r.n % 2 == 0) RED else GREEN, sizes = if (r.n > 1) [r.n, calls] else item.sizes);
        Count();
        sums[r.n] = (if (r.n in sums) sums[r.n] else 100) + (if (calls > 2) 1 else 2);
        if (calls == 1) {
            sums[-1] = FLAG.key;
            assert TEXT == (key = 1, value = "two") && FLAG.value == true, f"{TEXT} {FLAG}";
            sums.remove(-1);
            assert f"{item} {{{sums}}}" == "(name = none, color = RED, sizes = [], at = (x = 0, y = 0)) {{0: 102}}";
        }
        // The record comes first, then the new values in the order in which they are written.
        assert Counted() with (y = Count(), x = Count() * 2) == (x = calls * 2, y = calls - 1, z = calls - 2);
        calls -= 3;
        send r.from, eResp, (item = item with (at = (x = item.at.x, y = sums[r.n])), text = f"{item.name} {calls * 2} {if (calls > 1) "many" else "one"}", extra = if (calls > 1) r.n else "first");
    }

    fun Counted(): (x: int, y: int, z: int) {
        return (x = 0, y = 0, z = Count());
    }

    fun Count(): int {
        calls += 1;
        return calls;
    }
}

machine Client [buffer = queue] {
    var texts: seq[string];

    entry {
        var server = new Server();
        for (i in 0 ..< 3) {
            send server, eReq, (from = this, n = if (i == 2) 0 else i);
        }
    }
    on eResp do (r) {
        var first = r.item.at;
        var second = first with (x = first.x + 7);
        var parts = [first with (y = 1), second];
        assert first == r.item.at && second.x == first.x + 7 && parts[1] with (x = 0) != parts[1];
        texts.append(if (r.item.color == GREEN) f"green {r.text}" else f"{r.extra}: {r.item.at.y}");
        assert texts.size() < 3 || texts[2] == "0: 103", f"{texts}";
    }
}

test tcValues {
    system { Client, Server };
    main Client;
}
