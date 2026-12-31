//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// Values inside 'any': their order, how they print, equality with 'null', and casts.

enum Color { RED = 3, BLUE = 1, GREEN = 2 }
enum Animal { CAT, DOG }

event eBox: (v: any, who: machine);
event eOut: any;
event eNested: map[int, seq[(k: Color, w: float)]];

machine Boxer {
    var all: set[any];
    var byKey: map[any, int];
    var who: machine;
    var none: machine;
    var color: Color;
    var rec: (k: Color, w: float);
    var pair: (int, bool);

    start state Ready {
        on eBox do (b: (v: any, who: machine)) {
            var x: any;
            who = b.who;
            all += (b.v);
            byKey[b.v] = sizeof(all);
            send who, eOut, b.v;
            print format("{0} {1} {2}", all, byKey, b.v);
            print format("{0} {1} {2} {3} {4} {5}", color, rec, pair, none, who, eOut);

            x = none;
            assert x == null;
            x = pair;
            assert (x as (int, bool)).1 == false;
            x = 7;
            assert x == 7 && x != 7.0 && !(x == "7");
            assert (x as int) + 1 == 8;
        }
        on eNested do (m: map[int, seq[(k: Color, w: float)]]) {
            var x: any;
            var back: map[int, seq[(k: Color, w: float)]];
            var v: any;
            var wide: (any, seq[any]);
            x = m;
            back = x as map[int, seq[(k: Color, w: float)]];
            assert back == m;
            back[1][0].k = GREEN;
            assert back != m && m[1][0].k == RED;
            print format("{0} {1}", x, back[1][0].w);
            send who, eOut, back;
            all += (back);
            all += (m[1]);
            all += (keys(m));
            // Named tuples go by their field names first.
            all += ((left = 1, right = 2));
            all += ((from = 9, right = 0));
            all += ((from = 0, till = 7));
            all += ((from = 8, right = 0));
            // A tuple whose parts become 'any', and an empty collection without a variable.
            wide = (5, keys(m));
            assert wide.0 == 5 && wide.1[1] == 1;
            wide = (null, default(seq[int]));
            assert wide.0 == null && sizeof(default(seq[int])) == sizeof(wide.1);
            foreach (v in all) { print format("- {0}", v); }
        }
    }
}

machine Main {
    start state S {
        entry {
            var b: machine;
            var s: seq[(k: Color, w: float)];
            var m: map[int, seq[(k: Color, w: float)]];
            b = new Boxer();
            send b, eBox, (v = 5, who = this);
            send b, eBox, (v = DOG, who = this);
            send b, eBox, (v = RED, who = this);
            send b, eBox, (v = BLUE, who = this);
            send b, eBox, (v = CAT, who = this);
            send b, eBox, (v = "text", who = this);
            send b, eBox, (v = this, who = this);
            send b, eBox, (v = eOut, who = this);
            send b, eBox, (v = 1.5, who = this);
            send b, eBox, (v = true, who = this);
            send b, eBox, (v = null, who = this);
            s += (0, (k = RED, w = 0.25));
            m[1] = s;
            m[0] = default(seq[(k: Color, w: float)]);
            send b, eNested, m;
        }
        ignore eOut;
    }
}

test tcBox [main=Main]: { Main, Boxer };
