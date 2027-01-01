event ping: (sender: machine, id: int);
event pong: (id: int);

machine Main [buffer = queue] {
  var follower: machine;

  start state Init {
    entry {
      var id: int;
      follower = new Follower();
      id = 0;

      while(id < 2) {
        send follower, ping, (sender=this, id=id);
        print f"(inside) {id}: ping sent";
        receive {
            case pong (rsp: (id: int)) {
                id = rsp.id;
                print f"(inside) {id}: pong received";
           }
        }
        print f"(inside) {id}: done";
      }
      assert (id == 2), f"expected id to be 2, got {id}";

      send follower, ping, (sender=this, id=id);
      print f"(outside) {id}: ping sent";
      receive {
        case pong (rsp: (id: int)) {
            id = rsp.id;
            print f"(outside) {id}: pong received";
          }
      }

      assert (id != 3), f"expected id to be 3, got {id}"; // error
    }
  }
}

machine Follower [buffer = queue] {
  start state Init {
    on ping do (payload: (sender: machine, id: int)) {
      send payload.sender, pong, (id = payload.id+1,);
    }
  }
}
