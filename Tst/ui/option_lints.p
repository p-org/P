//@ mode: lint

// Only a machine variable that was never assigned gets a warning. An option says itself that it can
// be empty.

event ePing;

machine Main {
    var a: option[machine];
    var b: option[machine] = none;
    var c: machine;
    var m: map[int, machine];
    var pick: option[int];

    entry {
        if (var x = a) {
            send x, ePing;
        }
        send a.getOr(this), ePing;
        send b.value(), ePing;
        if (var y = m.get(3))
            send y, ePing;
        send c, ePing; //~ WARN L0104: machine reference 'c' is used in send without being initialized
        pick = none;
        if (pick != none) {
            print f"{pick}";
        }
        send this, ePing;
    }
    on ePing do {
        a = this;
    }
    on idle do {}
}

test tc {
    system { Main };
    main Main;
}
