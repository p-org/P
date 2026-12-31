//@ mode: compile-fail

machine Main(n: int) {
    entry {}
}

test tc [main = Main]: { Main }; //~ ERROR E0406: main machine 'Main' has parameters, but a test cannot give them a value yet
