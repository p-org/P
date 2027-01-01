//@ mode: compile-pass
//@ verify-lsp: true

// Comments and odd spacing around declarations. The formatter must keep all of them.

event ePing: int;
type tRec = (a: int, b: bool);

machine Main {
    var plain: int; // no value
    var count : int = 5; /* a value */ var next=-1;
    var /* one */ both /* two */ : /* three */ int /* four */ = /* five */ 6 /* six */ ;
    // a ghost field can have a value too
    ghost var steps: int = 1;
    var rec: tRec = (a = 1, b = false);
    var ev = ePing;

    start state S {
        entry {
            var a: int;
            var b, c: int;
            // before
            var d = 1; // after
            ghost var g = steps + 1;

            a = d;
            {   var e:int=a+1 ; // same line

                var f = (a = e, b = a == e);
                rec = f; }
            if (a == 1) { var h /* name */ = /* value */ a; a = h; } else { ghost var k: int; k = 1; }
            steps = g;
            // last
            var i: seq[(int, bool)];
        }
        ignore ePing;
    }
}

test tc {
  system { Main };
  main Main;
}
