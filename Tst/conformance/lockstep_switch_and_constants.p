//@ mode: conformance
//@ expect: pass
//@ engines: bugfinding, pex, pex+dpor, pex+ample, pex+symmetry, pex+bfs, pex+iddfs, pex+exact, rust-emit

// Every engine runs the same block of a 'switch', knows which enum a shared name belongs to, and
// uses the same values for constants.
enum Color { RED, GREEN, NONE }
enum Light { GREEN, YELLOW, NONE }

const STEPS: int = 3;
const LIGHTS: seq[Light] = [GREEN, NONE];
const FIRST = (color = Color.NONE, count = STEPS - 1);

event eReq: (from: machine, color: Color, n: int);
event eResp: (light: Light, n: int);

machine Server [buffer = queue] {
    var value: int = STEPS * 10;
    var calls: int;

    on eReq do (r) {
        var light: Light;
        switch (r.color) {
            case RED { light = NONE; }
            case GREEN { light = GREEN; }
            case NONE { light = LIGHTS[1]; value += 1; }
        }
        switch (Count(r.n)) {
            case 0, FIRST.count { value += 100; }
            case STEPS { value += 1000; }
            default { value -= 1; }
        }
        send r.from, eResp, (light = light, n = value + calls);
    }

    fun Count(n: int): int {
        calls += 1;
        return n + 1;
    }
}

machine Client [buffer = queue] {
    var total: int;
    var greens: int;

    entry {
        var server = new Server();
        send server, eReq, (from = this, color = FIRST.color, n = 0);
        send server, eReq, (from = this, color = GREEN, n = 1);
        send server, eReq, (from = this, color = RED, n = 2);
    }
    on eResp do (r) {
        total += r.n;
        if (r.light == GREEN) {
            greens += 1;
        }
        switch (r) {
            case (light = NONE, n = 31) { total += 10000; }
            default {}
        }
        assert greens <= 1;
    }
}

test tcSwitch {
    system { Client, Server };
    main Client;
}
