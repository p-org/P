//@ verify: pass
//@ check: pass
// Handlers directly in the body of a machine or a spec belong to one state without a name.
event eAdd: int;
event eTotal: int;

machine Sum {
    var total: int;

    entry {
        total = 1;
    }
    on eAdd do (n: int) {
        if (n > 0) {
            total = total + n;
        }
        announce eTotal, total;
    }
    ignore eTotal;
}

spec NeverNegative observes eTotal {
    var last: int;

    on eTotal do (n: int) {
        assert n >= 0;
        last = n;
    }
}

machine Main {
    entry {
        var sum: machine;
        sum = new Sum();
        send sum, eAdd, 1;
        send sum, eAdd, 0 - 4;
    }
    ignore eAdd, eTotal;
}

invariant total_is_not_negative: forall (s: Sum) :: s.total >= 0;
invariant totals_sent: forall (e: eTotal) :: sent e || unsent e ==> e.payload >= 0;

test tc {
  system { Main, Sum };
  main Main;
  check NeverNegative;
}
