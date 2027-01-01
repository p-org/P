event ping0: machine;
event ping1: machine;
event pong0;
event pong1;

machine Main [buffer = queue] {
  var Follower0: machine;
  var Follower1: machine;
  var count: int;

  start state Init {
    entry {
      var id: int;
      Follower0 = new Follower();
      Follower1 = new Follower();
      id = 1;
      while(id <= 2) {
        send Follower1, ping0, this;
        print f"{id}: ping0 sent";
        receive {
            case pong0 {
                count = (count + 1) * id;
                print f"{id}: pong0 received";
           }
        }
        count = (count + 1) * id;
        print f"{id}: done";
        id = id + 1;
      }
      assert(count == 14), f"count = {count}";
    }
  }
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
