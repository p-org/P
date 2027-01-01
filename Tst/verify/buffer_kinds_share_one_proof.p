//@ verify: pass
//@ check: pass
// This holds in any order, so one proof covers every mix of buffers.
event eAdd: int;

machine Sum [buffer = perSender] {
    var total: int;

    start state S {
        on eAdd do (n: int) {
            if (n > 0) {
                total = total + n;
            }
        }
    }
}

machine Log [buffer = queue] {
    var last: int;

    start state S {
        on eAdd do (n: int) {
            if (n > last) {
                last = n;
            }
        }
    }
}

machine Main [buffer = bag] {
    start state S {
        entry {
            var sum: machine;
            var log: machine;
            sum = new Sum();
            log = new Log();
            send sum, eAdd, 1;
            send sum, eAdd, 2;
            send log, eAdd, 1;
            send log, eAdd, 2;
        }
        ignore eAdd;
    }
}

theorem T {
    invariant sum: forall (s: Sum) :: s.total >= 0;
    invariant log: forall (l: Log) :: l.last >= 0;
}

proof {
    prove T;
}

test tc {
  system { Main, Sum, Log };
  main Main;
}
