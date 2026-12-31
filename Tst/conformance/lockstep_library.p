//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+scalarset, pex+bfs, pex+iddfs, pex+exact, rust-emit

// Every engine agrees on the operations of the library, on numbers, texts, enums and records.

// All in one message, so that the searches have few orders to try.
event eGo: (ints: seq[seq[int]], sets: seq[(a: set[int], b: set[int])], floats: seq[seq[float]], words: seq[seq[string]], rows: seq[(id: int, tag: option[string])]);
event eText: string;

enum Color { RED, GREEN, BLUE }

fun show(all: seq[int]): string {
    var text = "";
    for (x in all) {
        text += f"{x} ";
    }
    return text;
}

machine Worker [buffer = queue] {
    var seen: seq[int];
    var colors: set[Color] = {RED};

    on eGo do (all) {
        Ints(all.ints);
        Sets(all.sets);
        Others(all.floats, all.words);
        var at = all.rows.indexOf((id = 2, tag = none));
        send this, eText, f"{at.getOr(-1)} {all.rows.indexOf((id = 1, tag = "b")) == none}";
    }
    on eText do (s) {}

    fun Ints(inputs: seq[seq[int]]) {
        for (s in inputs) {
            send this, eText, f"{s.sum()} {s.indexOf(2).getOr(-1)} {s.indexOf(9) == none}";
            if (s.size() > 0) {
                send this, eText, f"{s.min()} {s.max()}";
                send this, eText, show(s.slice(1, s.size()));
                send this, eText, show(s.slice(0, s.size() - 1) + [abs(s[0])]);
                send this, eText, f"{min(s[0], 0)} {max(s[0], 0)} {max(s[0], 1, s.last())}";
            }
            seen = seen + s;
            send this, eText, show(seen + seen);
        }
    }

    fun Sets(inputs: seq[(a: set[int], b: set[int])]) {
        for (both in inputs) {
            var a = both.a;
            var b = both.b;
            for (all in [a.union(b), a.intersect(b), a.difference(b), b.difference(a)]) {
                Tell(all);
            }
            send this, eText, f"{a.isSubsetOf(b)} {b.isSubsetOf(a)} {a.union(b) == b.union(a)}";
        }
        colors = colors.union({GREEN});
        send this, eText, f"{BLUE in colors} {GREEN in colors} {colors.isSubsetOf({RED, GREEN})}";
    }

    fun Others(floats: seq[seq[float]], words: seq[seq[string]]) {
        for (s in floats) {
            send this, eText, f"{s.sum()} {s.min()} {s.max()} {abs(s[0])}";
            send this, eText, f"{min(s[0], s[1])} {max(s[0], s[1])}";
        }
        for (s in words) {
            send this, eText, f"{s.min()} {s.max()} {min(s[0], s[1])} {max(s[0], s[1])}";
        }
    }

    fun Tell(all: set[int]) {
        var text = "";
        for (x in all) {
            text += f"{x} ";
        }
        send this, eText, f"{text}| {all.sum()} {all.size()}";
        if (all.size() > 0) {
            send this, eText, f"{all.min()} {all.max()}";
        }
    }
}

machine Main {
    entry {
        var w = new Worker();
        send w, eGo, (ints = [[3, 2, -5], [], [2, 2], [-4]], sets = [(a = {2, 3, 9}, b = {1, 2, 3}), (a = {}, b = {5}), (a = {5}, b = {5}), (a = {7, -1}, b = {-1, 0, 7})], floats = [[-1.5, 0.25, 2.0], [0.0, -0.0], [0.5, 0.5]], words = [["b", "a", "ab"], ["", "x"]], rows = [(id = 1, tag = "a"), (id = 2, tag = none)]);
    }
}

test tcLibrary {
    system { Main, Worker };
    main Main;
}
