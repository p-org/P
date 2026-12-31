//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact, rust-emit

// Every engine agrees on `forall`, `exists` and collections built with `for`.

enum Color { RED, GREEN, BLUE }

type tRow = (id: int, tag: option[string], color: Color);

// All in one message, so that the searches have few orders to try.
event eGo: (lists: seq[seq[int]], votes: seq[map[int, bool]], rows: seq[tRow]);
event eText: string;

pure double(n: int): int = n + n;

fun isBig(x: int): bool {
    var limit = 2;
    return x > limit;
}

fun show(all: seq[int]): string {
    var text = "";
    for (x in all) {
        text += f"{x} ";
    }
    return text;
}

machine Worker [buffer = queue] {
    var seen: set[int];

    on eGo do (all) {
        for (s in all.lists) {
            Lists(s);
        }
        for (votes in all.votes) {
            Votes(votes);
        }
        Rows(all.rows);
    }
    on eText do (s) {}

    fun Lists(s: seq[int]) {
        var n = 10;
        Bits([forall (x in s) :: x > 0, exists (x in s) :: x > 2, forall (x in s) :: isBig(x), exists (x in s) :: s.indexOf(x) != 0]);
        send this, eText, show([x + n for x in s]);
        send this, eText, show([double(x) for x in s if x != 2]);
        Tell({x / 2 for x in s});
        Tell({x for x in s if x !in seen});
        // The numbers of a range, which can be empty.
        send this, eText, show([s[s.size() - 1 - i] for i in 0 ..< s.size()]);
        send this, eText, show([i for i in 3 ..< s.size()]);
        send this, eText, show([s[i] for i in 1 ..< s.size() if s[i - 1] <= s[i]]);
        // Several variables, and queries inside others.
        Bits([forall (i in 0 ..< s.size(), j in 0 ..< i) :: s[j] <= s[i], exists (x in s, y in s) :: x + y == 5, forall (x in s) :: exists (y in s) :: y == -x]);
        send this, eText, show([sizeof({y for y in s if y < x}) for x in s]);
        seen = seen.union({x for x in s});
        n = [x for x in s if x > 1].sum() + {y % 3 for y in seen}.size();
        send this, eText, f"{n} { [[i for i in 0 ..< x].size() for x in s].sum() }";
    }

    fun Votes(votes: map[int, bool]) {
        var yes = {k for k, v in votes if v};
        Tell(yes);
        Tell({k for k in votes if !votes[k]});
        Bits([forall (k, v in votes) :: v ==> k in yes, exists (k, v in votes) :: !v && k > 1, {k for k in votes if votes[k]}.size() > votes.size() / 2, forall (k in votes) :: k in seen]);
        send this, eText, f"{ {v for k, v in votes}.size() }";
    }

    fun Rows(rows: seq[tRow]) {
        var colors = {r.color for r in rows};
        var tags = [r.tag for r in rows if r.tag != none];
        var found: set[option[string]];
        Bits([RED in colors, BLUE in colors, forall (r in rows) :: r.tag == none ==> r.color == RED]);
        found = {r.tag for r in rows};
        send this, eText, f"{tags.size()} {found.size()} {none in found} { {(r.color, r.id > 1) for r in rows}.size() }";
        send this, eText, show([r.id for r in [r with (id = r.id * 10) for r in rows]]);
    }

    fun Bits(bits: seq[bool]) {
        var text = "";
        for (b in bits) {
            text += if (b) "1" else "0";
        }
        send this, eText, text;
    }

    fun Tell(all: set[int]) {
        var text = "";
        for (x in all) {
            text += f"{x} ";
        }
        send this, eText, f"{text}| {all.sum()} {all.size()}";
    }
}

machine Main {
    entry {
        var w = new Worker();
        send w, eGo, (lists = [[3, 2, 5], [], [2, 2], [-1, 1, 4, 0]], votes = [{1: true, 2: false, 3: true}, {}, {5: false}], rows = [(id = 1, tag = "a", color = GREEN), (id = 2, tag = none, color = RED), (id = 3, tag = "b", color = GREEN)]);
    }
}

test tcQueries {
    system { Main, Worker };
    main Main;
}
