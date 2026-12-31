//@ mode: compile-fail

event eNone;
event eInt: int;
event eAlso: int;
event eText: string;
event eMore: int;

machine M {
    start state S {
        entry (x) {} //~ ERROR E0305: 'x' needs a type: `entry (x: T)`
        on eNone do (x) {} //~ ERROR E0305: 'eNone' has no payload
        on eMore, eText do (x) {} //~ ERROR E0305: 'eMore' and 'eText' have different payloads, so 'x' needs a type: `(x: any)`
        on eInt goto S with (x) { x = "text"; } //~ ERROR E0201: type mismatch: expected 'int', found 'string'

        on eAlso do (x) { missing = x.field; } //~ ERROR E0102: undefined variable 'missing'
        //~ ERROR E0205: cannot access field 'field' on type 'int'

        on eUnknown do (x) { x = 1; } //~ ERROR E0103: undefined event 'eUnknown'
        exit {
            receive {
                case eNone (x) {} //~ ERROR E0305: 'eNone' has no payload
                case eInt, eText (x) {} //~ ERROR E0305: 'eInt' and 'eText' have different payloads, so 'x' needs a type: `(x: any)`
                case eAlso (x) { x = true; } //~ ERROR E0201: type mismatch: expected 'int', found 'bool'
            }
        }
    }
}
