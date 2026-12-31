//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

machine Main {
    var i: int;
    start state S {
        entry {
            if (i == 0) var a = 1; //~ ERROR E0013: a variable declaration must be inside a block
            while (i > 0) var b: int; //~ ERROR E0013: a variable declaration must be inside a block
            foreach (i in default(seq[int])) ghost var c: int = 1; //~ ERROR E0013
            if (i == 0) { var d = 1; } else var e = 1; //~ ERROR E0013
            i = 1;
        }
    }
}
