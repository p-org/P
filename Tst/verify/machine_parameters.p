//@ verify: pass
//@ check: pass
// A parameter has its value as soon as the machine exists, before its entry code has run. The
// machines at the start of the proof can have any arguments, so the 'init-condition' is needed.
event eAdd: int;
event eTotal: int;

machine Sum(step: int, reader: Main, others: set[Main]) {
    var total: int;
    var started: bool;

    start state S {
        entry {
            started = true;
        }
        on eAdd do (n: int) {
            if (n > 0) {
                total = total + step;
            }
            send reader, eTotal, total;
        }
        ignore eTotal;
    }
}

machine Main {
    start state S {
        entry {
            var sum: machine;
            var others: set[Main];
            others.add(this);
            sum = new Sum(step = 2, reader = this, others = others);
            new Sum(3, this, others);
            send sum, eAdd, 1;
        }
        ignore eAdd, eTotal;
    }
}

init forall (s: Sum) :: s.step > 0 && s.reader is Main;

invariant has_reader: forall (s: Sum) :: s.reader is Main;
invariant step_is_positive: forall (s: Sum) :: s.step > 0;
invariant total_is_not_negative: forall (s: Sum) :: s.total >= 0;
invariant totals_sent: forall (e: eTotal) :: sent e || unsent e ==> e.payload >= 0;

test tc {
  system { Main, Sum };
  main Main;
}
