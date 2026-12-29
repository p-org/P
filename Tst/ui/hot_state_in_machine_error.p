//@ mode: compile-fail

machine BadTempMachine {
    start hot state Waiting { //~ ERROR E0306: temperature
        entry {}
    }
}
