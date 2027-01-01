event eNext;

machine ChangRoberts(driver: machine, N: int, ids: map[int, int]) [buffer = queue] {
  var nodes : seq[int];
  var msgs : map[int, seq[int]];
  var newMsgs : seq[int];
  var initiator : map[int, bool];
  var st : map[int, int];
  var pc : map[int, int];
  start state Init {
    entry {
      var i : int;
      var emptySeq : seq[int];
      while (i < N) {
        nodes.insert(i, i + 1);
        msgs.insertNew(i + 1, emptySeq);
        initiator.insertNew(i + 1, choose());
        if (initiator[i + 1]) {
          st.insertNew(i + 1, 0);
        } else {
          st.insertNew(i + 1, 1);
        }
        pc.insertNew(i + 1, 0);
        i = i + 1;
      }
    }
    on eNext do {
      var i : int;
      var succ : int;
      var j : int;
      var choices : seq[(int, int, int, int)];
      var newMsgs : seq[int];
      while (i < nodes.size()) {
        if (i + 1 == nodes.size()) {
          succ = 0;
        } else {
          succ = i + 1;
        }
        if (pc[nodes[i]] == 0) {
          if(initiator[nodes[i]]) {
            if (!(ids[nodes[i]] in msgs[nodes[succ]])) {
              choices.append((0, nodes[i], nodes[succ], ids[nodes[i]]));
            }
          } else {
            pc[nodes[i]] = 1;
          }
        } else {
          while (j < msgs[nodes[i]].size()) {
            if (!(msgs[nodes[i]][j] in msgs[nodes[succ]]) &&
                ((st[nodes[i]] == 1) || msgs[nodes[i]][j] < ids[nodes[i]])) {
              choices.append((1, nodes[i], nodes[succ], msgs[nodes[i]][j]));
            } else {
              if (st[nodes[i]] != 2) {
                if(msgs[nodes[i]][j] == ids[nodes[i]]) {
                  choices.append((2, nodes[i], 0, msgs[nodes[i]][j]));
                }
              }
            }
            j = j + 1;
          }
        }
        i = i + 1;
      }
      if (choices.size() > 0) {
        i = choose(choices.size() - 1);
        if (choices[i].0 == 0) {
          print("n0");
          msgs[choices[i].2].append(choices[i].3);
          pc[choices[i].1] = 1;
        } else {
          // first msg update
          j = 0;
          while (j < msgs[choices[i].1].size()) {
            if (msgs[choices[i].1][j] != choices[i].3) {
              newMsgs.append(msgs[choices[i].1][j]);
            }
            j = j + 1;
          }
          msgs[choices[i].1] = newMsgs;
          if (choices[i].0 == 1) {
            print("n1");
            st[choices[i].1] = 1;
            msgs[choices[i].2].append(choices[i].3);
          } else {
            print("win");
            st[choices[i].1] = 2;
          }
        }
        send driver, eNext;
      }
    }
  }
}
machine Main [buffer = queue] {
  var changRoberts : machine;
  start state Init {
    entry {
      var ids : map[int,int];
      ids.insertNew(1, 3);
      ids.insertNew(2, 2);
      ids.insertNew(3, 7);
      ids.insertNew(4, 8);
      ids.insertNew(5, 9);
      ids.insertNew(6, 10);
      ids.insertNew(7, 1);
      ids.insertNew(8, 4);
      ids.insertNew(9, 6);
      ids.insertNew(10, 5);
      changRoberts = new ChangRoberts(driver=this, N=6, ids=ids);
      send changRoberts, eNext;
    }
    on eNext do {
      send changRoberts, eNext;
    }
  }
}
