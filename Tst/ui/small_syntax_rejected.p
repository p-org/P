//@ mode: compile-fail

event eGo: int;

machine M {
    var s: set[int];
    var type: int; //~ ERROR E0010: reserved keyword 'type' cannot be used as an identifier
    fun NoType(x) {} //~ ERROR E0010: expected ':', found ')'
    fun NoEvent() { receive { case (x) {} } s = {}; } //~ ERROR E0010: expected identifier, found '('
    fun NoCase() { receive { } receive { on eGo do (x) { } } receive { case eGo (x) { }; x = 1; } } //~ ERROR E0010: 'receive' requires at least one 'case'
    //~ ERROR E0010: 'receive' requires at least one 'case'
    //~ ERROR E0012: expected '}', found identifier
    start state S {
        entry {
            assert !1 in s; //~ ERROR E0010: `!1 in` means `(!1) in`; write `1 !in ...`, or add the parentheses
            assert !(1 in s) && !this in s; //~ ERROR E0010: `!this in` means `(!this) in`; write `this !in ...`, or add the parentheses
            assert 1 not in s; //~ ERROR E0010: write `!in` instead of `not in`
        }
        on eGo do (x) { assert x !in s; ; }
    }
}
