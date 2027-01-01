machine PongDongMachine(pingid: machine) [buffer = queue] {
    start state _Init {
      entry
      {
        goto WaitPing;
      }
    }

    state WaitPing {
      on Ping do {
        send pingid, Pong;
        goto WaitDing;
      }
		
    }

    state WaitDing {
        on Ding do {
        send pingid, Dong;
        goto WaitPing;
      }
    }	
}
