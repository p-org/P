//@ mode: compile-pass
//@ verify-lsp: true

// Comments, spacing and invariants of 'for' loops. 'for' is not a reserved word.

event ePing: int;

fun for(a: int, b: int) {}

machine Main {
    var nums: seq[int];
    var ages: map[string, int];

    start state S {
        entry {
            var for: int;
            for = 1;
            for(1, 2);
            for (x in nums) {}
            for(x in nums)print format("{0}",x);
            for /* a */ ( /* b */ x /* c */ in /* d */ nums /* e */ ) /* f */ { } // g
            for (k,v in ages) { print k; }
            for ( k /* a */ , /* b */ v /* c */ in ages) {
                // only a comment
            }
            for (i in 0..<3) {}
            for (i in 0 /* a */ ..< /* b */ sizeof(nums) + 1) {}
            for (i in 0 ..< 3)
                invariant low: i >= 0; // about i
                // about both
                invariant i <= 3;
            {
                for (j in i ..< 3) invariant j >= i; nums += (0, j);
            }
            for (x in nums) invariant true; { }
        }
        ignore ePing;
    }
}
