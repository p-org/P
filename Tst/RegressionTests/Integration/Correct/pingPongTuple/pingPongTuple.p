event ping0: machine;
event ping1: machine;
event pong0;
event pong1;

type tFollower = (follower: machine, id: int);

machine Main {
  var Follower0: machine;
  var Follower1: machine;
  var Controller: machine;

  start state Init {
    entry {
      Follower0 = new Follower();
      Follower1 = new Follower();
      Controller = new Controller(Follower0 = Follower0, Follower1 = Follower1);
      debug();
    }
  }

  fun debug() {
    var followerName: map[tFollower, int];
    var tF: tFollower;
    var id: int;

    tF = (follower=Follower0, id=0);
    followerName.insertNew(tF, choose(5));
    print f"pushing key1 {tF} with value {followerName[tF]}";

    tF = (follower=Follower1, id=1);
    followerName.insertNew(tF, 2);
    print f"pushing key2 {tF} with value {followerName[tF]}";

    if (tF in followerName) {
        print f"key {tF} is present with value={followerName[tF]}";
    } else {
        assert false, f"key {tF} is absent";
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
