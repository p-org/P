/****************************
Node machine sends a pong message on receiving a ping
*****************************/
machine Node [buffer = queue] {
  start state WaitForPing {
    on ePing do (req: (fd: FailureDetector, trial: int)) {
      FailureInjector.UnReliableSend(req.fd, ePong, (node = this, trial = req.trial));
    }

    on FailureInjector.eShutDown do {
      raise halt;
    }
  }
}