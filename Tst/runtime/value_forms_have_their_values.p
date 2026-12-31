//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+bfs
//@ verify-fmt: true

// 'if (c) a else b', 'r with (f = x)' and f"a {x}" as values, in every place that takes one.
enum Color { RED, GREEN }

enum Light { GREEN, OFF }

type tReq = (id: int, color: Color, tags: seq[int], inner: (low: int, high: int));

// The order in which constants are declared does not matter.
const FIRST: tReq = (id = 1, color = GREEN, tags = [1, 2], inner = (low = 0, high = 9));
const THIRD = SECOND with (inner = SECOND.inner with (low = 5)) with (id = 3);
const SECOND = FIRST with (id = FIRST.id + 1, color = RED);
const BRACES = f"{{}} \"quoted\"\n";

event eReq: tReq;
event eText: string;

spec Requests(limit: int) observes eReq, eText {
    var last: tReq;
    var texts: int;

    on eReq do (r) {
        last = if (r.id > last.id) r else last with (id = last.id + 1);
        assert last.id <= limit, f"{last} is over {limit}";
    }
    on eText do (text) {
        texts += if (text == f"{texts}: {last.id}") 1 else 0;
        assert texts > 0;
    }
}

machine Main {
    var r: tReq;
    var numbers: map[int, string];
    var log: seq[string];

    entry {
        assert SECOND == (id = 2, color = RED, tags = [1, 2], inner = (low = 0, high = 9));
        assert THIRD == (id = 3, color = RED, tags = [1, 2], inner = (low = 5, high = 9));
        assert BRACES == "{} \"quoted\"\n";

        // The record that 'with' reads stays as it is.
        r = FIRST;
        var other = r with (tags = [], id = r.id + 10);
        assert r == FIRST && other.tags.size() == 0 && other.id == 11 && other.color == GREEN;
        // Also a local variable, a parameter and an element of a collection.
        var moved = other with (id = 12) with (id = other.id + 2);
        assert other.id == 11 && moved.id == 13 && Renamed(other) == 111 && other.id == 11;
        var all = [other];
        moved = all[0] with (id = 14);
        assert all[0].id == 11 && other.id == 11 && moved.id == 14;
        r = r with (id = r.inner.high, inner = r.inner with (high = r.id));
        assert r.id == 9 && r.inner == (low = 0, high = 1);
        assert r with (id = 4).id == 4 && r with (id = 5).id == 5;

        // The 'else' part goes as far as it can.
        assert (if (true) 1 else 2 + 3) == 1 && (if (true) 1 else 2) + 3 == 4;
        assert 10 - (if (r.id > 100) 1 else 2) == 8 && 8 == 10 - (if (r.id > 100) 1 else 2);
        assert Size(5) == "small" && Size(50) == "medium" && Size(500) == "large";

        // The place gives both values their type.
        var light: Light = if (r.id == 9) GREEN else OFF;
        var color = if (light == GREEN) Color.GREEN else RED;
        var items: seq[int] = if (color == RED) [1] else [];
        var some: any = if (color == RED) 1 else "text";
        assert light == GREEN && color == GREEN && items == [] && some == "text";
        assert (if (items.size() > 0) items else [7]) == [7];
        var target: machine = if (items == []) this else null;

        numbers[if (color == GREEN) 1 else 2] = f"{color}";
        assert numbers == {1: "GREEN"};
        log.append(f"{r.id}" + (if (r.id > 1) "s" else ""));
        assert log == ["9s"];
        // Before, between and after the values, and in text without values.
        assert f"\"\t{r.id}\\{r.id}\n\"" == "\"\t" + "9" + "\\" + "9" + "\n\"";
        assert f"\"\\\n{{}}" == "\"\\\n{}" && f"a\\{r.id}" != f"a{r.id}";

        announce eReq, FIRST;
        send target, eReq, FIRST;
        send target, eReq, if (color == RED) FIRST else SECOND;
        send target, eText, f"0: {THIRD.id}";
    }
    on eReq do (q) {
        assert q in {FIRST, SECOND} && (if (q.id == 1) q.color == GREEN else q.color == RED);
    }
    on eText do (text) {
        assert text == "0: 3";
        while (if (r.id > 0) r.id != 3 else false) {
            r = r with (id = r.id - 1);
        }
        assert r.id == 3;
    }

    fun Renamed(q: tReq): int {
        var copy = q with (id = 100);
        return copy.id + q.id;
    }

    fun Size(n: int): string {
        return if (n < 10) "small" else if (n < 100) "medium" else "large";
    }
}

test tcForms {
    system { Main };
    main Main;
    check Requests(3);
}
