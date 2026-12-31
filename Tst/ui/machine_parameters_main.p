//@ mode: compile-fail

machine Main(n: int) {
    entry {}
}

test tc [main = Main]: { Main }; //~ ERROR E0406: main machine 'Main' has parameters, so the test needs the form `test T { system M; main Main(...); }`
