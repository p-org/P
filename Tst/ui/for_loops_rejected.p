//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

event ePing: int;
param size: int;

machine Main {
    var nums: seq[int];
    var ages: map[string, int];
    var points: seq[(x: int, y: int)];
    var count: int;

    start state S {
        entry {
            var a: int;
            var b: bool;
            for (x in count) {} //~ ERROR E0210: a number is not a collection; to count, write '0 ..< n'
            for (x in b) {} //~ ERROR E0210: goes through a seq, a set, a map or a range, found 'bool'
            for (k, v in nums) {} //~ ERROR E0210: two variables go through a map, found 'seq[int]'
            for (k, v in 0 ..< 3) {} //~ ERROR E0210: a range has one variable; remove 'v'
            for (i in 0 ..< 2.5) {} //~ ERROR E0201: expected 'int', found 'float'
            for (i in b ..< 3) {} //~ ERROR E0201: expected 'int', found 'bool'
            for (x in missing) { a = b; } //~ ERROR E0102: undefined identifier 'missing'
            //~ ERROR E0201: expected 'int', found 'bool'

            for (a in nums) {} //~ ERROR E0101: 'a' is already a variable
            for (count in nums) {} //~ ERROR E0101: 'count' is already a field
            for (i in 0 ..< 3) { for (i in 0 ..< 3) {} } //~ ERROR E0101: 'i' is already a variable
            for (k, k in ages) {} //~ ERROR E0101: 'k' is already a variable
            for (size in nums) {} //~ ERROR E0101: 'size' is already a global param
            for (i in 0 ..< 3) { var i = 2; } //~ ERROR E0101: 'i' is already a variable

            for (x in nums) { x = 1; } //~ ERROR E0206: 'x' is the variable of a 'for' loop and cannot be changed
            for (x in nums) { x += 1; } //~ ERROR E0206: 'x' is the variable
            for (i in 0 ..< 3) { i -= 1; } //~ ERROR E0206: 'i' is the variable
            for (k, v in ages) { v = 1; } //~ ERROR E0206: 'v' is the variable
            for (p in points) { p.x = 1; } //~ ERROR E0206: 'p' is the variable
            for (x in nums) { foreach (x in nums) {} } //~ ERROR E0206: 'x' is the variable
            for (x in nums) {
                receive {
                    case ePing: (n: int) { x = n; } //~ ERROR E0206: 'x' is the variable
                }
            }

            for (x in nums) {}
            a = x; //~ ERROR E0102: undefined identifier 'x'
            for (i in i ..< 3) {} //~ ERROR E0102: undefined identifier 'i'
            for (x in nums) invariant x > 0; {} //~ ERROR E0210: an invariant holds between two rounds of the loop, where 'x' has no value
            for (k, v in ages) invariant v > 0; {} //~ ERROR E0210: where 'v' has no value
            for (i in 0 ..< 3) invariant i + 1; {} //~ ERROR E0201: expected 'bool', found 'int'
            break; //~ ERROR E0208
        }
        on ePing do {
            receive {
                case ePing: { break; } //~ ERROR E0208
            }
        }
    }
}
