//@ mode: compile-pass
//@ verify-fmt: true
//@ verify-lsp: true

// 'if (c) a else b' and 'r with (f = x)' can be used wherever a value can.
enum Color { RED, GREEN }

enum Light { GREEN, OFF }

type tReq = (id: int, light: Light, tags: seq[int], next: machine);

// A constant can use one that is declared after it.
const RIGHT = ORIGIN with (x = ONE);
const ONE = 1;
const ORIGIN = (x = 0, y = 0);

event eReq: tReq;
event eColor: Color;

machine Main {
    var req: tReq;
    var place: (x: int, y: int) = RIGHT with (y = -1);
    var seen: map[int, Light];

    entry {
        var n: int = if (RIGHT.x == 1) 2 else 3;
        var light: Light;
        var some: any = if (n > 1) 1 else "text";
        var tags = if (n > 1) [1, 2] else [];
        var lights: map[Light, int];
        var other: machine = if (n > 1) this else null;
        light = if (n > 1) GREEN else OFF;
        light = if (n > 1) if (n > 2) GREEN else OFF else GREEN;
        light = if (n > 1) GREEN else if (n > 2) GREEN else OFF;
        assert (if (n > 1) RED else Color.GREEN) == RED && light == (if (n > 1) GREEN else OFF);
        req = req with (id = n, light = GREEN, tags = if (n > 1) [] else [n]);
        req = req with (id = 1) with (id = req.id + 1);
        req = (if (n > 1) req else req with (next = this)) with (id = 2);
        n = req with (id = 7).id + (if (n > 1) 1 else 2) * 3;
        n = -(if (n > 1) 1 else 2);
        seen[if (n > 1) 1 else 2] = if (n > 1) GREEN else OFF;
        if (if (n > 1) true else false) {
            new Other(if (n > 1) 1 else 2, place with (x = 2));
        } else if (n > 0) {
            n = 1;
        }
        for (i in 0 ..< if (n > 1) 2 else 3) {
            tags.append(i);
        }
        switch (if (n > 1) RED else GREEN) {
            case RED {}
            case GREEN {
                n = 1;
            }
        }
        while (if (n > 1) n < 3 else false) {
            n += if (n > 1) 1 else 2;
        }
        send if (other == this) this else other, eReq, req with (next = this);
        send this, if (n > 1) eReq else eReq, req;
        send this, eColor, if (n > 1) GREEN else RED;
        assert Best(place, place with (x = 1)) == place, f"{place with (x = 1)}";
        assert !(if (n > 1) true else false) || n > 1;
        assert (if (n > 1) n else 0) in {0, 1, 2};
        // The value that has a type gives it to the other one.
        assert (if (n > 1) [] else tags).size() == 0 && [] == (if (n > 1) [] else tags);
        assert GREEN == (if (n > 1) GREEN else light) && light in (if (n > 1) lights else {});
        assert (if (n > 1) GREEN else light) == light && (if (n > 1) tags else []) != [];
    }
    on eReq do (r) {
        req = r with (id = r.id - 1);
        if (r.id > 0) {
            raise eReq, r with (id = 0);
        }
    }
    ignore eColor;

    fun Best(a: (x: int, y: int), b: (x: int, y: int)): (x: int, y: int) {
        return if (a.x > b.x) a else b;
    }
}

machine Other(count: int, place: (x: int, y: int)) {
    entry {}
}

test tcForms {
    system { Main, Other };
    main Main;
}
