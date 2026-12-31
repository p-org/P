//@ mode: conformance
//@ expect: pass
//@ engines: pex, rust-emit

// A machine that creates others sends to the machines that it created, and passes on their
// constructor arguments.

type tConfig = (name: string, limits: seq[int]);
enum Role { PRIMARY, BACKUP }

event eStart: int;
event ePing: (from: machine, round: int);
event ePong: machine;

machine Worker {
    var role: Role;
    start state Ready {
        entry (r: Role) { role = r; }
        on ePing do (p: (from: machine, round: int)) { send p.from, ePong, this; }
    }
}

machine Logger {
    start state Ready {
        entry (c: tConfig) { assert c.name == "log" && sizeof(c.limits) == 2; }
        on ePing do (p: (from: machine, round: int)) { }
    }
}

machine Manager {
    var workers: seq[machine];
    var logger: machine;
    var pongs: set[machine];

    start state Ready {
        on eStart do (n: int) {
            var i: int;
            var w: machine;
            var limits: seq[int];
            limits += (0, 10);
            limits += (1, 20);
            logger = new Logger((name = "log", limits = limits));
            while (i < n) {
                workers += (i, new Worker(RoleOf(i)));
                i = i + 1;
            }
            foreach (w in workers) {
                assert w != null && w != this && w != logger;
                send w, ePing, (from = this, round = i);
            }
            send logger, ePing, (from = this, round = 0);
            send makeWorker(BACKUP), ePing, (from = this, round = 9);
        }
        on ePong do (w: machine) { pongs += (w); }
    }

    fun RoleOf(i: int): Role {
        if (i == 0) { return PRIMARY; }
        return BACKUP;
    }
}

fun makeWorker(r: Role): machine {
    return new Worker(r);
}

machine Main {
    start state S {
        entry {
            send new Manager(), eStart, 2;
        }
    }
}

test tcCreate [main=Main]: { Main, Manager, Worker, Logger };
