//@ mode: check
//@ buffer: queue=pass, perSender=pass, bag=pass

// Each client's own messages stay in order, whatever the other client does.

event eAppend: (client: int, n: int);

machine Log [buffer = perSender] {
    var last: map[int, int];

    start state S {
        entry {
            last[0] = 0;
            last[1] = 0;
        }
        on eAppend do (m: (client: int, n: int)) {
            assert m.n == last[m.client] + 1;
            last[m.client] = m.n;
        }
    }
}

machine Client {
    start state S {
        entry (arg: (log: machine, id: int)) {
            send arg.log, eAppend, (client = arg.id, n = 1);
            send arg.log, eAppend, (client = arg.id, n = 2);
        }
    }
}

machine Main {
    start state S {
        entry {
            var log: machine;
            log = new Log();
            new Client((log = log, id = 0));
            new Client((log = log, id = 1));
        }
    }
}

test tc [main=Main]: { Main, Client, Log };
