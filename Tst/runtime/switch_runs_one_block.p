//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+bfs
//@ verify-fmt: true

// The value is computed once, exactly one block runs, and nothing falls through.
enum Color { RED, GREEN, BLUE }

const FIRST = 1;

machine Main {
    var calls: int;
    var steps: seq[string];

    entry {
        assert Name(RED) == "red" && Name(GREEN) == "other" && Name(BLUE) == "other";
        assert Kind(FIRST) == "one" && Kind(2) == "few" && Kind(-3) == "few" && Kind(7) == "many";
        assert Kind(10 / 10) == "one";

        switch (Next()) {
            case 0 { steps.append("zero"); }
            case 2, 3 { steps.append("two or three"); }
            case FIRST { steps.append("one"); }
            default { steps.append("default"); }
        }
        assert calls == 1 && steps == ["one"];

        // Without a case for it, nothing happens.
        switch (calls) { case 5 { assert false; } default {} }

        // The value is not read again after a block changes it.
        switch (calls) {
            case 1 { calls = 2; }
            case 2 { calls = 3; }
            default { assert false; }
        }
        assert calls == 2;

        steps = [];
        for (i in 0 ..< 5) {
            switch (i) {
                case 1 { continue; }
                case 3 { steps.append("stop"); break; }
                default { steps.append("go"); }
            }
            steps.append("end");
        }
        assert steps == ["go", "end", "go", "end", "stop"], format("{0}", steps);

        // Only one of the last blocks goes on to the next round by itself.
        steps = [];
        for (i in 0 ..< 3) {
            switch (i) {
                case 0 { continue; }
                default { steps.append("go"); }
            }
        }
        for (i in 0 ..< 3) {
            if (i == 1) {
                steps.append("one");
            } else {
                continue;
            }
        }
        assert steps == ["go", "go", "one"];

        // Different types.
        Values((1, true), eGo, 1.5, "a");
        Nested(GREEN, 2);
    }

    fun Next(): int {
        calls += 1;
        return calls;
    }

    fun Name(c: Color): string {
        switch (c) {
            case RED { return "red"; }
            case GREEN, BLUE { return "other"; }
        }
    }

    fun Kind(n: int): string {
        switch (n) {
            case FIRST { return "one"; }
            case 2, -3 { return "few"; }
            default { return "many"; }
        }
    }

    fun Values(p: (int, bool), e: event, f: float, s: string) {
        var found: int;
        switch (p) { case (1, false) { assert false; } case (1, true) { found += 1; } default {} }
        switch (e) { case halt { assert false; } case eGo { found += 1; } default {} }
        switch (f) { case 1.5 { found += 1; } default {} }
        switch (s) { case "a", "b" { found += 1; } default {} }
        assert found == 4;
    }

    fun Nested(c: Color, n: int) {
        switch (c) {
            case GREEN {
                switch (n) { case 2 { return; } default {} }
                assert false;
            }
            default { assert false; }
        }
    }
}

event eGo;

test tcSwitch {
    system { Main };
    main Main;
}
