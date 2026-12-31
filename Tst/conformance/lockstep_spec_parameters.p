//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit, observe

// Specs with parameters in the checker, in the monitor of a log, and in generated Rust.

enum Level { LOW = 0, HIGH = 5 }

event eReading: (sensor: int, level: Level);
event eDone;

spec InOrder(sensors: seq[int], levels: map[int, Level], name: string) observes eReading, eDone {
    var next: int;
    var text: string;

    start hot state Reading {
        entry {
            // The parameters have their values already.
            next = sizeof(sensors) - 1;
            text = name;
        }
        on eReading do (r: (sensor: int, level: Level)) {
            assert r.sensor == sensors[next], "wrong sensor";
            assert r.level == levels[r.sensor], "wrong level";
            text = format("{0}, {1}", text, r.sensor);
            next = next - 1;
            if (next < 0) {
                goto Done;
            }
        }
    }

    cold state Done {
        ignore eReading, eDone;
    }
}

spec Few(most: int, allowed: set[Level], strict: bool) observes eReading {
    var seen: int;

    on eReading do (r: (sensor: int, level: Level)) {
        seen = seen + 1;
        assert !strict || r.level in allowed, "this level is not allowed";
        assert seen <= most, "too many readings";
    }
}

machine Main {
    entry {
        announce eReading, (sensor = 3, level = HIGH);
        announce eReading, (sensor = 1, level = LOW);
        announce eDone;
    }
}

fun Sensors(): seq[int] {
    var sensors: seq[int];
    sensors += (0, 1);
    sensors += (1, 3);
    return sensors;
}

fun Levels(): map[int, Level] {
    var levels: map[int, Level];
    levels[1] = LOW;
    levels[3] = HIGH;
    return levels;
}

fun Only(level: Level): set[Level] {
    var levels: set[Level];
    levels += (level);
    return levels;
}

test tcLockstepSpecParameters {
    system { Main };
    main Main;
    check InOrder(name = "sensors", sensors = Sensors(), levels = Levels());
    check Few(2, Only(LOW), false), Few(most = 7, allowed = default(set[Level]), strict = false);
}
