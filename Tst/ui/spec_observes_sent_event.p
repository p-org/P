//@ mode: compile-pass
//@ verify-lsp: true

// Every way in which a module can send an event that a spec observes. None may be an error.

event eEntry;
event eExit;
event eTransition;
event eReceive;
event eFromCaller;
event eOverwritten;
event eStored;
event eInTuple;
event eGo;

type tMessage = (target: machine, name: event);

fun relay(e: event) {
    announceTwice(e);
}

fun announceTwice(e: event) {
    announce e;
    announce e;
}

machine Direct {
    start state First {
        entry {
            announce eEntry;
            send this, eGo;
            receive {
                case eGo {
                    announce eReceive;
                }
            }
            relay(eFromCaller);
            send this, eGo;
        }
        exit {
            announce eExit;
        }
        on eGo goto Second with {
            announce eTransition;
        }
    }
    state Second {}
}

// The argument is not what the helper sends, so the helper counts as sending any event.
machine Overwrites {
    start state S {
        entry {
            helper(eGo);
        }
        ignore eGo, eOverwritten;
    }
    fun helper(e: event) {
        e = eOverwritten;
        send this, e;
    }
}

machine Stores {
    var next: event;
    start state S {
        entry {
            next = eStored;
            send this, next;
        }
        ignore eStored;
    }
}

machine Tuple {
    start state S {
        entry {
            deliver((target = this, name = eInTuple));
        }
        ignore eInTuple;
    }
    fun deliver(m: tMessage) {
        send m.target, m.name;
    }
}

machine Worker {
    start state S {
        ignore eGo;
    }
}

machine Boss
receives;
{
    start state S {
        entry {
            var w: Worker;
            w = new Worker();
            send w, eGo;
            send w, halt;
        }
    }
}

spec SeesDirect observes eEntry, eExit, eTransition, eReceive, eFromCaller {
    start state S { ignore eEntry, eExit, eTransition, eReceive, eFromCaller; }
}
spec SeesOverwritten observes eOverwritten {
    start state S { ignore eOverwritten; }
}
spec SeesStored observes eStored {
    start state S { ignore eStored; }
}
spec SeesInTuple observes eInTuple {
    start state S { ignore eInTuple; }
}
spec SeesGo observes eGo {
    start state S { ignore eGo; }
}

interface IWorker();

module Hidden = hidee eGo in { Boss, Worker };
module Renamed = rename Worker to IWorker in { Boss, Worker };

test tcDirect {
  system { Direct };
  main Direct;
  check SeesDirect;
}
test tcOverwritten {
  system { Overwrites };
  main Overwrites;
  check SeesOverwritten;
}
test tcStored {
  system { Stores };
  main Stores;
  check SeesStored;
}
test tcTuple {
  system { Tuple };
  main Tuple;
  check SeesInTuple;
}
// Hiding an event keeps other modules from sending it, but a spec still sees it.
test tcHidden {
  system Hidden;
  main Boss;
  check SeesGo;
}
test tcRenamed {
  system Renamed;
  main Boss;
  check SeesGo;
}
