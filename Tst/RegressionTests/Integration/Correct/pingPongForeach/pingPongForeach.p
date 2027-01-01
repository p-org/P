event ping0: machine;
event ping1: machine;
event pong0;
event pong1;

machine Main {
  var Follower0: machine;
  var Follower1: machine;
  var Controller: machine;
  var count: int;

  start state Init {
    entry {
      Follower0 = new Follower();
      Follower1 = new Follower();
      Controller = new Controller(Follower0 = Follower0, Follower1 = Follower1);
      debug();
      assert(count == 4), f"count = {count}";
    }
  }

  fun debug() {
    var allFollowers: set[machine];

    allFollowers.add(Follower0);
    allFollowers.add(Follower1);

    for(follower in allFollowers) {
        print f"Follower {follower}";
        count = count + 1;
    }

    for(follower in allFollowers) {
        print f"(repeat) Follower {follower}";
        count = count + 1;
    }
  }
}

machine Controller(Follower0: machine, Follower1: machine) [buffer = queue] {

  start state Init {
    entry {
      goto Send;
    }
  }
  state Send {
    entry {
      send Follower0, ping0, this;
      send Follower1, ping1, this;
      goto WaitPong1;
    }
  }
  state WaitPong1 {
    on pong0 goto WaitPong2;
    on pong1 goto WaitPong2;
  }
  state WaitPong2 {
    on pong0 goto Done;
    on pong1 goto Done;
  }
  state Done {}
}

machine Follower [buffer = queue] {
  start state Init {
    on ping0 do (sender: machine) {
      send sender, pong0;
    }
    on ping1 do (sender: machine) {
      send sender, pong1;
    }
  }
}
