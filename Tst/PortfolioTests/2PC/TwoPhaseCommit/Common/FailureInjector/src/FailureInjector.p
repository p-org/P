/*
The failure injector machine randomly selects a replica machine and enqueues the special event "halt".
*/
event eDelayNodeFailure;
// event: event sent by the failure injector to shutdown a node
event eShutDown: machine;

machine FailureInjector(start_nodes: set[machine], start_nFailures: int) [buffer = queue] {
  var nFailures: int;
  var nodes: set[machine];

  start state Init {
    entry {
      nFailures = start_nFailures;
      nodes = start_nodes;
      assert nFailures < nodes.size();
      goto FailOneNode;
    }
  }

  state FailOneNode {
    entry {
      var fail: machine;

      if(nFailures == 0)
        raise halt; // done with all failures
      else
      {
        if($)
        {
          fail = choose(nodes);
          send fail, eShutDown, fail;
          nodes.remove(fail);
          nFailures = nFailures - 1;
        }
        else {
          send this, eDelayNodeFailure;
        }
      }
    }

    on eDelayNodeFailure goto FailOneNode;
  }
}

// function to create the failure injection
fun CreateFailureInjector(config: (nodes: set[machine], nFailures: int)) {
  new FailureInjector(start_nodes = config.nodes, start_nFailures = config.nFailures);
}

// failure injector module
module FailureInjector = { FailureInjector };