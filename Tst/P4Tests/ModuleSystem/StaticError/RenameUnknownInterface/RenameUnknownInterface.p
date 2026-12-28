// StaticError: rename references an interface that does not exist in the inner module.

event ePing;
interface IPeer() receives ePing;

machine Peer receives ePing; {
  start state S { ignore ePing; }
}

module M = rename INonExistent to INew in { Peer -> IPeer };
