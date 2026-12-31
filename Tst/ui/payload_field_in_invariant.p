//@ mode: compile-pass

// In an invariant, `e.payload` is the whole payload, unless the payload has a field of that name.

event eRecord: (payload: int, extra: int);
event eNumber: int;

machine Main {
    entry {
        send this, eRecord, (payload = 1, extra = 2);
        send this, eNumber, 1;
    }
    ignore eRecord, eNumber;
}

invariant field: forall (e: eRecord) :: sent e ==> e.payload > 0 && e.extra == 2;
invariant whole: forall (e: eNumber) :: sent e ==> e.payload > 0;
