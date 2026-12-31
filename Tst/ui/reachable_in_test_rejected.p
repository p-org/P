//@ mode: compile-fail
//@ verify-lsp: true

event eAdd: int;

machine Counter {
    var count: int;
    start state Counting {
        on eAdd do (n: int) {
            count += n;
        }
    }
}

machine Driver(n: int) {
    start state Init {
        entry {
            send new Counter(), eAdd, n;
        }
    }
}

invariant positive: forall (c: Counter) :: c.count >= 0;

reachable done: exists (c: Counter) :: c.count == n; //~ ERROR E0102: undefined identifier 'n'

test tcNames(n: int in [1, 2]) {
    system { Counter };
    main Driver(n);
    reachable one: exists (c: Counter) :: c.count == 1;
    reachable one: exists (c: Counter) :: c.count == 1; //~ ERROR E0101: duplicate reachable declaration 'one'
    reachable done: exists (c: Counter) :: c.count == 1; //~ ERROR E0101: duplicate reachable declaration 'done'
    reachable positive: exists (c: Counter) :: c.count == 1; //~ ERROR E0101: duplicate reachable declaration 'positive'
}

test tcTypes(m: int in [1, 2]) {
    system { Counter };
    main Driver(m);
    reachable number: m + 1; //~ ERROR E0451: reachable expression must have type 'bool', found 'int'
    reachable text: exists (c: Counter) :: c.count == "one"; //~ ERROR E0201
    reachable ofOther: exists (c: Counter) :: c.count == n; //~ ERROR E0102: undefined identifier 'n'
}
