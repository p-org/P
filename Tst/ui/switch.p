//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

enum Color { RED, GREEN, BLUE }
enum Light { GREEN, YELLOW }

const LIMIT = 10;

event eGo: Color;
event eStop;

machine M {
    var seen: seq[Color];

    entry {
        send this, eGo, RED;
    }
    on eGo do (color) {
        switch (color) {
            case RED {
                seen.append(RED);
            }
            case GREEN, BLUE {
                var other = color;
                seen.append(other);
            }
        }
        // A 'break' and a 'continue' belong to the loop.
        for (c in seen) {
            switch (c) {
                case RED { continue; }
                default { break; }
            }
        }
    }
    ignore eStop;

    // Every case returns, so the function does.
    fun Name(c: Color): string {
        switch (c) {
            case Color.RED { return "red"; }
            case GREEN { return "green"; }
            case BLUE { return "blue"; }
        }
    }

    fun Next(l: Light): Light {
        switch (l) { case GREEN { return YELLOW; } case YELLOW { return GREEN; } }
    }

    fun Grade(n: int): int {
        switch (n % (LIMIT + 1)) {
            case 0, -1 { return 0; }
            case LIMIT { return 2; }
            default { return 1; }
        }
    }

    fun Bool(b: bool): int {
        switch (b) { case true { return 1; } case false { return 0; } }
    }

    fun Others(s: string, f: float, e: event, p: (int, bool)) {
        switch (s) { case "a", "b" {} default {} }
        switch (f) { case 1.5 {} default {} }
        switch (e) { case eStop, halt {} default {} }
        switch (p) { case (1, true) {} case (1, false) {} default {} }
    }

    // It is not a reserved word.
    fun switch(n: int): int {
        return n;
    }

    fun Uses(): int {
        switch(3);
        return switch(3);
    }
}

test tcSwitch {
    system { M };
    main M;
}
