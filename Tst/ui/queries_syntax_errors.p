//@ mode: compile-fail
//@ flags: --collecting

machine Main {
    var nums: seq[int];
    var some: set[int];
    var ages: map[int, int];
    var ok: bool;

    start state S {
        entry {
            nums = [x for (x in nums)]; //~ ERROR E0010: a 'for' inside a collection has no parentheses: write 'for x in s'
            nums = [x for x: int in nums]; //~ ERROR E0010: the elements have a type already; remove ':' and the type
            nums = [x for var x in nums]; //~ ERROR E0010: 'for' declares its variable; remove 'var'
            nums = [x for x in nums if x > 0, 3]; //~ ERROR E0010: a collection has one 'for' and nothing else; use a loop for more
            nums = [1, x for x in nums]; //~ ERROR E0010: a collection has one 'for' and nothing else; use a loop for more
            nums = [x for x in nums for y in nums]; //~ ERROR E0010: a collection has one 'for' and nothing else; use a loop for more
            nums = [x for x in 0 .. 3]; //~ ERROR E0010: a range is written with '..<', as its end is not a part of it
            nums = [x for x]; //~ ERROR E0010: expected 'in', found ']'
            nums = [for x in nums]; //~ ERROR E0010: expected ',' or ']', found identifier
            nums = [x for x in nums if]; //~ ERROR E0010: expected expression, found ']'
            some = {1, x for x in nums}; //~ ERROR E0010: a collection has one 'for' and nothing else; use a loop for more
            some = {x for x in nums if x > 0, 3}; //~ ERROR E0010: a collection has one 'for' and nothing else; use a loop for more
            ages = {x: 0 for x in nums}; //~ ERROR E0010: a map cannot be built with 'for'; fill it in a loop
            ages = {1: 0, x: 0 for x in nums}; //~ ERROR E0010: a map cannot be built with 'for'; fill it in a loop
            ok = forall (x: int in nums) :: x > 0; //~ ERROR E0010: the elements have a type already; remove ':' and the type
            ok = forall x in nums :: x > 0; //~ ERROR E0010: the variables of 'forall' are in parentheses
            //~ HELP write 'forall (x in s) :: ..' or 'forall (x: T) :: ..'
            ok = exists k, v in ages :: v > 0; //~ ERROR E0010: the variables of 'exists' are in parentheses
            ok = forall x: int :: x > 0; //~ ERROR E0010: the variables of 'forall' are in parentheses
            ok = forall (x in nums) x > 0; //~ ERROR E0010: expected '::', found identifier 'x'
            ok = exists (x in nums, 3) :: x > 0; //~ ERROR E0010: expected identifier, found integer literal
            ok = exists (i in 0 .. 3) :: i > 0; //~ ERROR E0010: a range is written with '..<', as its end is not a part of it
            ok = 3 in 0 ..< 4; //~ ERROR E0010: a range such as '0 ..< n' only works in 'for', 'forall' and 'exists'
            //~ HELP to test a number, write 'lo <= x && x < hi'
            nums = 0 ..< 4; //~ ERROR E0010: a range such as '0 ..< n' only works in 'for', 'forall' and 'exists'
            nums = default(seq[int]);
            nums = [x for x in nums}; //~ ERROR E0010: expected ']', found '}'
        }
    }
} //~ ERROR E0010: unexpected token '}' at top level
