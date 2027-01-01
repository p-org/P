//@ mode: compile-pass
//@ verify-lsp: true

// Spacing, comments and parentheses. The words 'done_with' and 'decreasing' can be variables.

machine Main {
    var n: int;
    var m: map[int, (a: int, b: seq[float])];
    ghost var steps: int;
    ghost var visits: map[int, int];

    start state S {
        entry {
            var decreasing, done_with: int;
            n+=1;
            n -=/* x */ 1 /* y */; // z
            n /* a */ *= /* b */ 2;
            n /=2;
            n %= -3;
            n += (1);
            n += (n + 1) * 2;
            n += ((n + 1));
            n -= (1);
            n += 1.5 to int;
            m[1].b[ 0 ]*=2.0;
            m[choose(2)].a += 1;
            steps += 1;
            visits[visits.keys()[0]] += steps;
            visits[visits.size()] += 1;
            while (n > 0)
                decreasing -= 1;
            while (n > 0)
                decreasing *= 1;
            while (n > 0)
                done_with %= 1;
        }
    }
}
