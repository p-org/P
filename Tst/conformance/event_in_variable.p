//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// An event held in a variable goes out with the payload that the statement gives it.

event eForward: (dst: machine, ev: event, n: int);
event eNum: int;
event ePair: (int, int);
event eAny: any;
event eBare;

machine Relay {
    var last: event;
    var seen: seq[int];

    start state Ready {
        on eForward do (f: (dst: machine, ev: event, n: int)) {
            last = f.ev;
            assert last == f.ev;
            if (last == eNum) {
                send f.dst, last, f.n;
                raise last, f.n + 1;
            } else if (last == ePair) {
                send f.dst, last, (f.n, f.n + 1);
                announce last, (f.n, f.n);
            } else if (last == eAny) {
                send f.dst, last, f.n;
                send f.dst, last, null;
                send f.dst, last;
            } else {
                send f.dst, last;
                raise last;
            }
        }
        on eNum do (n: int) { seen += (sizeof(seen), n); }
        on eBare do { seen += (sizeof(seen), -1); }
    }
}

machine Main {
    start state S {
        entry {
            var r: machine;
            r = new Relay();
            send r, eForward, (dst = this, ev = eNum, n = 5);
            send r, eForward, (dst = this, ev = ePair, n = 6);
            send r, eForward, (dst = this, ev = eAny, n = 7);
            send r, eForward, (dst = this, ev = eBare, n = 8);
        }
        on eNum do (n: int) { assert n == 5; }
        on ePair do (p: (int, int)) { assert p == (6, 7); }
        on eAny do (v: any) { assert v == null || v == 7; }
        ignore eBare;
    }
}

test tcRelay [main=Main]: { Main, Relay };
