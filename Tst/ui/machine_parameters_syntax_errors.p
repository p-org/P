//@ mode: compile-fail

event eGo: int;

machine Empty() { //~ ERROR E0010: a machine without parameters has no parentheses after its name
    start state S {}
}

spec Watches(n: int) observes eGo { //~ ERROR E0010: only a machine can have parameters
    ignore eGo;
}

machine Untyped(n) { //~ ERROR E0010: expected ':', found ')'
    start state S {}
}

machine Main {
    entry {
        new Main(1, n = 2); //~ ERROR E0010: name every argument or none of them
        new Main(n = 1, 2); //~ ERROR E0010: name every argument or none of them
    }
}
