//@ verify: pass
//@ check: skip
// The variables of an axiom can have the name of a machine's variable, or 's'.
event e;
pure half(n: int): int;
axiom axiom_0: forall (count: int, s: int) :: count > 0 && s == count ==> half(count) < s;
machine Main {
    var count: int;
    start state S {
        entry { count = 4; assert half(count) < 4; }
        ignore e;
    }
}
test tc [main=Main]: { Main };
