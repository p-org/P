//@ mode: compile-fail
//@ flags: --collecting
//@ verify-lsp: true

event ePing: int;

type tPoint = (x: int, y: int);

const LIMIT = 3;

param size: int;

pure isSmall(n: int): bool = forall (i: int) :: i < n;
pure first(s: seq[int]): seq[int] = [size for size in s]; //~ ERROR E0101: 'size' is already a global param; choose another name

machine Main {
    var nums: seq[int];
    var some: set[int];
    var ages: map[string, int];
    var words: set[string];
    var points: seq[tPoint];
    var count: int;
    var ok: bool;

    start state S {
        entry {
            var a: int;

            // What a query goes through.
            nums = [x for x in count]; //~ ERROR E0210: a number is not a collection; to count, write '0 ..< n'
            nums = [x for x in ok]; //~ ERROR E0210: 'for' goes through a seq, a set, a map or a range, found 'bool'
            nums = [k for k, v in nums]; //~ ERROR E0210: two variables go through a map, found 'seq[int]'
            nums = [i for i, j in 0 ..< 3]; //~ ERROR E0210: a range has one variable; remove 'j'
            nums = [i for i in 0 ..< 2.5]; //~ ERROR E0201: type mismatch: expected 'int', found 'float'
            nums = [x for x in missing]; //~ ERROR E0102: undefined identifier 'missing'
            ok = forall (x in count) :: x > 0; //~ ERROR E0210: a number is not a collection; to count, write '0 ..< n'
            ok = exists (k, v in some) :: k > 0; //~ ERROR E0210: two variables go through a map, found 'set[int]'

            // The order of a set is not known.
            nums = [x for x in some]; //~ ERROR E0201: the elements of a set have no order, so they cannot make a sequence
            //~ HELP build a set: '{.. for ..}'
            nums = [v for k, v in ages]; //~ ERROR E0201: the keys of a map have no order, so they cannot make a sequence

            // Types.
            nums = [x > 0 for x in nums]; //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
            some = [x for x in nums]; //~ ERROR E0201: type mismatch: expected 'set[int]', found 'seq[int]'
            words = {x for x in nums}; //~ ERROR E0201: type mismatch: expected 'string', found 'int'
            some = {x for x in nums if x}; //~ ERROR E0201: type mismatch: expected 'bool', found 'int'
            ok = forall (x in nums) :: x; //~ ERROR E0201: quantifier body must have type 'bool', found 'int'
            ok = {x for x in nums}; //~ ERROR E0201: type mismatch: expected 'bool', found 'set[int]'
            nums = [none for x in nums]; //~ ERROR E0201: 'none' is an empty option, but the type here is 'int'
            points = [(x = x) for x in nums]; //~ ERROR E0201: type mismatch: expected '(x: int, y: int)', found '(x: int)'

            // Names.
            nums = [a for a in nums]; //~ ERROR E0101: 'a' is already a variable; choose another name
            nums = [count for count in nums]; //~ ERROR E0101: 'count' is already a field; choose another name
            nums = [size for size in nums]; //~ ERROR E0101: 'size' is already a global param; choose another name
            nums = [LIMIT for LIMIT in nums]; //~ ERROR E0101: 'LIMIT' is already a constant; choose another name
            nums = [ePing for ePing in nums]; //~ ERROR E0101: 'ePing' is already an event; choose another name
            some = {k for k, k in ages}; //~ ERROR E0101: 'k' is already a variable; choose another name
            ok = forall (x in nums) :: exists (x in nums) :: x > 0; //~ ERROR E0101: 'x' is already a variable; choose another name
            ok = forall (x in nums, x in nums) :: x > 0; //~ ERROR E0101: 'x' is already a variable; choose another name
            nums = [x for x in x]; //~ ERROR E0102: undefined identifier 'x'
            nums = [x for x in nums];
            a = x; //~ ERROR E0102: undefined identifier 'x'
            for (x in nums) {
                nums = [x for x in nums]; //~ ERROR E0101: 'x' is already a variable; choose another name
            }

            // Only specifications look at all values of a type.
            ok = forall (x: int) :: x > 0; //~ ERROR E0451: quantifier expression is only allowed in verification specifications
            //~ HELP for the elements of a collection, write 'forall (x in s) :: ..'
            ok = exists (x in nums, y: int) :: x > y; //~ ERROR E0451: quantifier expression is only allowed in verification specifications
        }
    }
}

invariant news: forall new (e: ePing, x in {1}) :: x > 0; //~ ERROR E0451: 'new' is about messages, so its variables have types: write 'e: E'
invariant onlyNew: forall new (x in {1}) :: x > 0; //~ ERROR E0451: 'new' is about messages, so its variables have types: write 'e: E'
invariant taken: forall (m: Main, m in {1}) :: m > 0; //~ ERROR E0101: 'm' is already a variable; choose another name
