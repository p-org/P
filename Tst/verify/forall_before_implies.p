//@ verify: pass
//@ check: skip
// True: if no integer were 5, neither would 5 be. Without the parentheses in Lean this would say
// that every `i` is 5.
event eGo: (n: int);
machine Main {
    start state S {
        entry {
            send this, eGo, (n = 5,);
        }
        ignore eGo;
    }
}
Theorem T { invariant fine: (forall (i: int) :: i != 5) ==> 5 != 5; }
Proof { prove T; }
test tc [main=Main]: { Main };
