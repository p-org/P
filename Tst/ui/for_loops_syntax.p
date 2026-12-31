//@ mode: compile-fail
//@ flags: --collecting

machine Main {
    var nums: seq[int];
    start state S {
        entry {
            for (var x in nums) {} //~ ERROR E0010: 'for' declares its variable; remove 'var'
            for (x: int in nums) {} //~ ERROR E0010: the elements have a type already; remove ':' and the type
            for (i in 0 .. 3) {} //~ ERROR E0010: a range is written with '..<', as its end is not a part of it
            for (i in 0 ..< ) nums -= (0); //~ ERROR E0010: expected expression
            for (x in nums nums -= (0); //~ ERROR E0010: expected ')'
            nums = default(seq[int]);
        }
    }
}
