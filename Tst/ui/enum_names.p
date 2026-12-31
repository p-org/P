//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// Two enums can have values with the same name. The place decides which one is meant, and
// 'Color.GREEN' says it.
enum Color { RED, GREEN, NONE }
enum Light { GREEN, YELLOW, NONE }

event eColor: Color;
event ePair: (light: Light, n: int);

machine M(first: Light) {
    var color: Color;
    var light: Light;
    var lights: set[Light];
    var seen: map[Light, Color];
    var last: Light = NONE;
    var history: seq[Color] = [NONE, RED];

    entry {
        var next: Light = GREEN;
        color = GREEN;
        light = NONE;
        assert color == GREEN && GREEN == next && light != GREEN;
        assert color == Color.GREEN && light == Light.NONE;
        assert (light = NONE, n = 1) == (light = last, n = 1) && (NONE, 1) == (last, 1);
        lights += (GREEN);
        lights = {GREEN, NONE};
        assert GREEN in lights && Light.YELLOW !in lights;
        assert light in {GREEN, NONE} && color !in [NONE];
        seen[GREEN] = NONE;
        assert seen[GREEN] == NONE && GREEN in seen;
        color = RED;
        next = Swap(NONE);
        next = choose({GREEN, NONE});
        send this, eColor, NONE;
        send this, ePair, (light = NONE, n = 1);
        if (first == GREEN) {
            new M(NONE);
            new Fields();
        }
    }

    on eColor do (c) {
        assert c == NONE;
    }
    on ePair do (p) {
        assert p.light == NONE && last == NONE;
    }

    fun Swap(l: Light): Light {
        if (l == GREEN) {
            return NONE;
        }
        return GREEN;
    }
}

// A variable can have the name of an enum value's enum; then '.' reads its field.
machine Fields {
    entry {
        var Light: (GREEN: int) = (GREEN = 3);
        assert Light.GREEN == 3;
    }
}

test tcNames {
    system { M, Fields };
    main M(GREEN);
}
