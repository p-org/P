//@ mode: lint
//@ verify-lsp: true
// A local variable without a default value needs one on every way through the code to its first use.

type tReq = (from: machine, n: int);

event eGo;
event eReq: tReq;
event eStop;

fun afterIf(m: machine) {
    var a: machine;
    var b: machine;
    if ($) {
        a = m;
        b = m;
    } else {
        a = m;
    }
    print f"{a}";
    print f"{b}"; //~ WARN L0104: 'b' may have no value here
}

fun afterLoops(m: machine, all: set[machine]) {
    var a: machine;
    var b: machine;
    var c: machine;
    var d: machine;
    for (x in all) {
        a = x;
        print f"{a}";
    }
    print f"{a}"; //~ WARN L0104: 'a' may have no value here
    while ($) {
        b = m;
    }
    print f"{b}"; //~ WARN L0104: 'b' may have no value here
    while (true) {
        if ($) {
            break;
        }
        c = m;
        if ($) {
            continue;
        }
        d = m;
        break;
    }
    print f"{c}"; //~ WARN L0104: 'c' may have no value here
    print f"{d}"; //~ WARN L0104: 'd' may have no value here
}

// Each round of a loop has a new variable.
fun inLoop(m: machine) {
    for (i in 0 ..< 3) {
        var a: machine;
        if (i > 0) {
            print f"{a}"; //~ WARN L0104: 'a' may have no value here
        }
        a = m;
    }
}

fun inExpressions(m: machine, all: set[machine]) {
    var a: machine;
    var b: machine;
    var c: machine;
    var e: event;
    var x: any;
    if ($ && a == m) { //~ WARN L0104: 'a' may have no value here
        return;
    }
    if (exists (y in all) :: y == b) { //~ WARN L0104: 'b' may have no value here
        return;
    }
    print f"{if ($) m else c}"; //~ WARN L0104: 'c' may have no value here
    send m, e; //~ WARN L0104: 'e' may have no value here
    print f"{x}"; //~ WARN L0104: 'x' may have no value here
}

// Only the first use on a way counts.
fun once(m: machine) {
    var a: machine;
    print f"{a}"; //~ WARN L0104: 'a' may have no value here
    print f"{a}";
    if ($) {
        print f"{a}";
    }
}

// A tuple has no value either if one of its parts has none.
fun tuples(m: machine) {
    var req: tReq;
    var pair: (int, event);
    var good: tReq;
    req.n = 3; //~ WARN L0104: 'req' may have no value here
    print f"{pair.0}"; //~ WARN L0104: 'pair' may have no value here
    good = (from = m, n = 1);
    good.n = 4;
}

machine Main {
    start state Init {
        entry {
            var a: machine;
            var b: machine;
            afterIf(this);
            afterLoops(this, {this});
            inLoop(this);
            inExpressions(this, {this});
            once(this);
            tuples(this);
            send this, eGo;
            send this, eReq, (from = this, n = 1);
            send this, eStop;
            receive {
                case eGo: {
                    a = this;
                    b = this;
                }
                case eReq: (r: tReq) {
                    a = r.from;
                }
                case eStop: {
                    return;
                }
            }
            send a, eGo;
            send b, eGo; //~ WARN L0104: 'b' may have no value here
        }
        ignore eGo, eReq, eStop;
    }
}

test tc {
    system { Main };
    main Main;
}
