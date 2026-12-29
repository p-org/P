//@ mode: compile-fail

machine GhostLeak {
    ghost var secretLog: int;
    var publicVal: int;

    start state Init {
        entry {
            secretLog = 10;
            publicVal = secretLog + 1; //~ ERROR E0452: ghost
        }
    }
}
