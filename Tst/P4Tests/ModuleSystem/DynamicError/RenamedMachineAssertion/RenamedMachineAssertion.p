// DynamicError: assertion fails at runtime across a renamed/composed module boundary.

event ePing: int;
interface IWorker() receives ePing;

machine Worker receives ePing; sends; {
  start state S {
    on ePing do (x: int) {
      assert x > 0, "expected positive payload";
    }
  }
}

machine Driver sends ePing; {
  start state S {
    entry {
      var w: IWorker;
      w = new IWorker();
      send w, ePing, 0;
    }
  }
}

test tcRenamedAssert [main=Driver]: compose { Worker -> IWorker }, { Driver };
