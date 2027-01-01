event PING : machine;
event PONG;
event SUCCESS;

machine Main [buffer = queue] {
    var server: machine;
	var XYZ: bool;
    start state Init {
        entry {
  	    server = new Server();
	    raise SUCCESS;   	
        }
		//static error:
		on PING do Action1;
		defer PING;
    }

    state SendPing {
        entry {
	    send server, PING, this;
	    raise SUCCESS;
	}
        on SUCCESS goto WaitPong;
     }

     state WaitPong {
		on PONG do Action1;
     }
	
	 fun Action1() {
		XYZ = true;
    }
}

machine Server [buffer = queue] {
    start state WaitPing {
        on PING goto SendPong;
    }

    state SendPong {
		entry (payload: machine) {
			send payload, PONG;
			raise SUCCESS;		 	
		}
        on SUCCESS goto WaitPing;
    }
}
