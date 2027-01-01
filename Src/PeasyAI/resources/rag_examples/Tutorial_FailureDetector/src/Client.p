/******************************************
Client machine that keeps track of the alive nodes in the system
*******************************************/

machine Client(nodes: set[Node]) [buffer = queue] {
  var myViewOfAliveNodes: set[Node];

  start state Init {
    entry{
      myViewOfAliveNodes = nodes;
      // do something with the alive nodes
    }

    on eNotifyNodesDown do (dead_nodes: set[Node]){
      var i : int;
      print f"Nodes {dead_nodes} are down!";
      while(i < dead_nodes.size())
      {
        myViewOfAliveNodes.remove(dead_nodes[i]);
        i = i + 1;
      }
    }
  }
}