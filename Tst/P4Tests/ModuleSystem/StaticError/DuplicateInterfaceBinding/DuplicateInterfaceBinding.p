// StaticError: two machines bound to the same interface in a union must fail module type-checking.

event ePing;
interface IPeer() receives ePing;

machine PeerA receives ePing; {
  start state S { ignore ePing; }
}

machine PeerB receives ePing; {
  start state S { ignore ePing; }
}

test tcDupBind [main=PeerA]: union { PeerA -> IPeer }, { PeerB -> IPeer };
