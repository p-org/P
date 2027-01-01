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
            all.add(b.v);
            byKey[b.v] = all.size();
            send who, eOut, b.v;
            print f"{all} {byKey} {b.v}";
            print f"{color} {rec} {pair} {none} {who} {eOut}";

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
            var wide: (any, seq[any]);
            x = m;
            back = x as map[int, seq[(k: Color, w: float)]];
            assert back == m;
            back[1][0].k = GREEN;
            assert back != m && m[1][0].k == RED;
            print f"{x} {back[1][0].w}";
            send who, eOut, back;
            all.add(back);
            all.add(m[1]);
            all.add(keys(m));
            // Named tuples go by their field names first.
            all.add((left = 1, right = 2));
            all.add((from = 9, right = 0));
            all.add((from = 0, till = 7));
            all.add((from = 8, right = 0));
            // A tuple whose parts become 'any', and an empty collection without a variable.
            wide = (5, keys(m));
            assert wide.0 == 5 && wide.1[1] == 1;
            wide = (null, default(seq[int]));
            assert wide.0 == null && default(seq[int]).size() == wide.1.size();
            for (v in all) { print f"- {v}"; }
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
            s.insert(0, (k = RED, w = 0.25));
            m[1] = s;
            m[0] = default(seq[(k: Color, w: float)]);
            send b, eNested, m;
        }
        ignore eOut;
    }
}

test tcBox {
  system { Main, Boxer };
  main Main;
}
