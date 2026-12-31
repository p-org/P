//@ mode: compile-fail

event eGo: int;

machine Empty() { //~ ERROR E0010: without parameters, there are no parentheses after the name
    start state S {}
}

scenario Watches(n: int) observes eGo { //~ ERROR E0010: a scenario cannot have parameters
    start state S { ignore eGo; }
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
