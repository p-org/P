//@ mode: check
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor
//@ verify-fmt: true

// The enums give different numbers to the values that they share.
enum Color { RED, GREEN, NONE }
enum Light { YELLOW = 5, NONE = 0, GREEN = 7 }

event ePair: (color: Color, light: Light);

spec SameNames observes ePair {
    on ePair do (p) {
        switch (p.light) {
            case GREEN { assert p.color == GREEN; }
            case NONE { assert p.color == NONE; }
            case YELLOW { assert false; }
        }
    }
}

machine Main {
    var counts: map[Light, int];
    var both: (Color, Light);

    entry {
        assert (Color.GREEN to int) == 1 && (Light.GREEN to int) == 7;
        assert format("{0} {1}", Color.NONE, Light.NONE) == "NONE NONE";
        send this, ePair, (color = GREEN, light = GREEN);
        send this, ePair, (color = NONE, light = NONE);
        assert default(Light) == NONE && default(Color) == RED;
        both = (NONE, GREEN);
        assert both == (NONE, GREEN) && (NONE, GREEN) == both && both != (GREEN, NONE);
    }
    on ePair do (p) {
        counts[p.light] = counts.get(p.light, 0) + 1;
    }
}

test tcNames {
    system { Main };
    main Main;
    check SameNames;
}
