event eSendP1 : int;
event eCollectP1 : int;
event eSendP2 : int;
event eCollectP2 : int;
event eReplyP1 : (acceptor : int, b : int);
event eReplyP2 : (acceptor : int, b : int);
event eRecvP3 : (acceptor : int, b : int);
event eNext;

machine Global(driver: machine, acceptors: seq[int], leaders: seq[int], slots: seq[int], ballots: seq[int], M: int) [buffer = queue] {
  var vals : seq[int];
  // acceptor
  var maxBal : map[int, int];
  var hVal : map[int, map[int, map[int, map[int, bool]]]];
  var decided : map[int, map[int, map[int, bool]]];
  // leader
  var b : map[int, int];
  var s : map[int, int];
  var elected : map[int, bool];
  var lv : map[int, int];
  var pVal : map[int, map[int, map[int, map[int, bool]]]];
  var pc : map[int, int];
  // quora
  var q1 : seq[map[int, bool]];
  var q2 : seq[map[int, bool]];
  // globals
  // ballot set
  var SentP1A : map[int, bool];
  // ballot, slot, value set
  var SentP2A : map[int, map[int, map[int, map[int, bool]]]];
  // ballot, slot, value set
  var SentP3A : map[int, map[int, map[int, bool]]];
  // ballot, ballot, slot, value set
  var SentP1B : map[int, map[int, map[int, map[int, bool]]]];
  // ballot, value set
  var SentP2B : map[int, map[int, bool]];
  var p1BSenderBallot : map[int, map[int, bool]];
  var p2BSenderBallot : map[int, map[int, bool]];
  var SatQ1 : map[int, bool];
  var SatQ2 : map[int, bool];
  var highestP1ABallot : int;

  start state Init {
    entry {
      var i : int;
      var j : int;
      var emptyVSet : map[int, bool];
      var emptyBalVSet : map[int, map[int, bool]];
      var emptySlotSet : map[int, map[int, bool]];
      var emptyValSet : map[int, map[int, map[int, bool]]];
      var quorumMap : map[int, bool];
      highestP1ABallot = -1;
      vals = leaders;
      vals.append(-1);
      emptyVSet[-1] = false;
      i = 0;
      while (i < vals.size()) {
        emptyVSet[vals[i]] = false;
        i = i + 1;
      }
      i = 0;
      emptyBalVSet[-1] = emptyVSet;
      while (i < ballots.size() + M) {
        emptyBalVSet[i] = emptyVSet;
        i = i + 1;
      }
      i = 0;
      emptySlotSet[-1] = emptyVSet;
      emptyValSet[-1] = emptyBalVSet;
      while (i < slots.size()) {
        emptySlotSet[slots[i]] = emptyVSet;
        emptyValSet[slots[i]] = emptyBalVSet;
        i = i + 1;
      }
      // acceptor initialization
      i = 0;
      while (i < acceptors.size()) {
        maxBal.insertNew(acceptors[i], -1);
        hVal.insertNew(acceptors[i], emptyValSet);
        hVal[acceptors[i]][-1][-1][-1] = true;
        decided.insertNew(acceptors[i], emptySlotSet);
        i = i + 1;
      }
      // leader initialization
      i = 0;
      while (i < leaders.size()) {
        b.insertNew(leaders[i], leaders[i] - acceptors.size());
        s.insertNew(leaders[i], 1);
        elected.insertNew(leaders[i], false);
        lv.insertNew(leaders[i], -1);
        pVal.insertNew(leaders[i], emptyValSet);
        pVal[leaders[i]][-1][-1][-1] = true;
        pc.insertNew(leaders[i], 0);
        i = i + 1;
      }
      // sent acc msgs
      i = 0;
      while (i < ballots.size() + M) {
        SentP1A.insertNew(i, false);
        SentP2A.insertNew(i, emptyValSet);
        SentP3A.insertNew(i, emptySlotSet);
        SentP1B.insertNew(i, emptyValSet);
        SentP2B.insertNew(i, emptyVSet);
        SatQ1[i] = false;
        SatQ2[i] = false;
        i = i + 1;
      }
      i = 0;
      while (i < acceptors.size()) {
        p1BSenderBallot[acceptors[i]] = SatQ1;
        p2BSenderBallot[acceptors[i]] = SatQ1;
        i = i + 1;
      }
      quorumMap.insertNew(1, false);
      quorumMap.insertNew(2, false);
      quorumMap.insertNew(3, false);
      quorumMap.insertNew(4, false);
      q1.insert(0, quorumMap);
      q1[0][1] = true;
      q1[0][2] = true;
      q1.insert(1, quorumMap);
      q1[1][3] = true;
      q1[1][4] = true;
      q2.insert(0, quorumMap);
      q2[0][1] = true;
      q2[0][2] = true;
      q2.insert(1, quorumMap);
      q2[1][2] = true;
      q2[1][4] = true;
      q2.insert(2, quorumMap);
      q2[2][1] = true;
      q2[2][4] = true;
      q2.insert(3, quorumMap);
      q2[3][2] = true;
      q2[3][3] = true;
    }

    on eNext do {
      var choices : seq[(int, int, int)];
      var choice : (int, int, int);
      var canReplyP1 : bool;
      var i : int;
      var j : int;
      var k : int;
      var l : int;
      var m : int;
      var chose : bool;
      while (i < acceptors.size()) {
        j = 0;
        while (j < ballots.size()) {
          if (ballots[j] >= maxBal[acceptors[i]]) {
            if (ballots[j] > maxBal[acceptors[i]] && SentP1A[ballots[j]]) {
              choices.append((0, acceptors[i], ballots[j]));
            }
            k = 0;
            chose = false;
            while (!chose && (k < slots.size())) {
              l = 0;
              while (!chose && (l < ballots.size() + M)) {
                m = 0;
                while (!chose && (m < vals.size())) {
                  if (SentP2A[ballots[j]][slots[k]][l][vals[m]]) {
                    if (ballots[j] > maxBal[acceptors[i]]) {
                      choices.append((1, acceptors[i], ballots[j]));
                      chose = true;
                    } else if (!hVal[acceptors[i]][slots[k]][l][vals[m]]) {
                      choices.append((1, acceptors[i], ballots[j]));
                      chose = true;
                    }
                  }
                  m = m + 1;
                }
                l = l + 1;
              }
              k = k + 1;
            }
          }
          j = j + 1;
        }
        i = i + 1;
      }
      i = 0;
      while (i < leaders.size()) {
        if((pc[leaders[i]] == 0 && (s[leaders[i]] in slots) && (b[leaders[i]] in ballots)) ||
           !(pc[leaders[i]] == 0)) {
          if (pc[leaders[i]] == 0) {
            pc[leaders[i]] = 1;
          }
          // P1L - try to get elected
          if (pc[leaders[i]] == 1) {
            if (elected[leaders[i]]) {
              pc[leaders[i]] = 3;
            }
            else {
              choices.append((3, leaders[i], b[leaders[i]]));
            }
          }
          if (pc[leaders[i]] == 2 || pc[leaders[i]] == 4) {
            // CP1L - collect responses
            if (pc[leaders[i]] == 2 && SatQ1[b[leaders[i]]]) {
              //canCollectP1.append(leaders[i]);
              choices.append((4, leaders[i], b[leaders[i]]));
            }
            // CP2L - collect responses
            if (pc[leaders[i]] == 4 && SatQ2[b[leaders[i]]]) {
              //canCollectP2.append(leaders[i]);
              choices.append((6, leaders[i], b[leaders[i]]));
            }
            if (highestP1ABallot > b[leaders[i]]) {
              // CP1L - collect responses
              if (pc[leaders[i]] == 2) {
                //canCollectP1.append(leaders[i]);
                choices.append((4, leaders[i], b[leaders[i]]));
              }
              // CP2L - collect responses
              if (pc[leaders[i]] == 4) {
                //canCollectP2.append(leaders[i]);
                choices.append((6, leaders[i], b[leaders[i]]));
              }
            }
          }
          // phase 2
          if (pc[leaders[i]] == 3) {
            // P2L
            choices.append((5, leaders[i], b[leaders[i]]));
          }
        }
        i = i + 1;
      }

      if (choices.size() > 0) {
        choice = choices[choose(choices.size() - 1)];
        if (choice.0 == 0) {
          raise eReplyP1, (acceptor=choice.1, b=choice.2);
        }
        else if (choice.0 == 1) {
          raise eReplyP2, (acceptor=choice.1, b=choice.2);
        }
        else if (choice.0 == 2) {
          raise eRecvP3, (acceptor=choice.1, b=choice.2);
        }
        else if (choice.0 == 3) {
          raise eSendP1, choice.1;
        }
        else if (choice.0 == 4) {
          raise eCollectP1, choice.1;
        }
        else if (choice.0 == 5) {
          raise eSendP2, choice.1;
        }
        else if (choice.0 == 6) {
          raise eCollectP2, choice.1;
        }
      }
    }

    on eReplyP1 do (pld : (acceptor : int, b : int)) {
      var i : int;
      var j : int;
      var k : int;
      var exists : bool;
      var forall : bool;
      print("replyP1");
      maxBal[pld.acceptor] = pld.b;
      i = 0;
      while (i < ballots.size() + M) {
        j = 0;
        while (j < slots.size()) {
          k = 0;
          while (k < vals.size()) {
            SentP1B[pld.b][slots[j]][i][vals[k]] = hVal[pld.acceptor][slots[j]][i][vals[k]];
            k = k + 1;
          }
          j = j + 1;
        }
        i = i + 1;
      }
      p1BSenderBallot[pld.acceptor][pld.b] = true;
      // reevaluate SatQ1
      i = 0;
      exists = false;
      while (i < q1.size()) {
        j = 0;
        forall = true;
        while (j < acceptors.size()) {
          if (q1[i][acceptors[j]] && !p1BSenderBallot[acceptors[j]][pld.b]) {
            forall = false;
          }
          j = j + 1;
        }
        exists = exists || forall;
        i = i + 1;
      }
      SatQ1[pld.b] = exists;
      send driver, eNext;
    }

    on eReplyP2 do (pld : (acceptor : int, b : int)) {
      var i : int;
      var j : int;
      var k : int;
      var choices : seq[(int, int, int)];
      var choice : (int, int, int);
      var exists : bool;
      var forall : bool;
      print("replyP2");
      maxBal[pld.acceptor] = pld.b;
      i = 0;
      while (i < ballots.size() + M) {
        j = 0;
        while (j < slots.size()) {
          k = 0;
          while (k < vals.size()) {
            if (SentP2A[pld.b][slots[j]][i][vals[k]] &&
                !hVal[pld.acceptor][slots[j]][i][vals[k]]) {
              choices.append((slots[j], i, vals[k]));
            }
            k = k + 1;
          }
          j = j + 1;
        }
        i = i + 1;
      }
      assert(choices.size() != 0);
      choice = choices[choose(choices.size() - 1)];
      hVal[pld.acceptor][choice.0][choice.1][choice.2] = true;
      SentP2B[pld.b][choice.2] = true;
      p2BSenderBallot[pld.acceptor][pld.b] = true;
      // reevaluate SatQ2
      i = 0;
      exists = false;
      while (i < q2.size()) {
        j = 0;
        forall = true;
        while (j < acceptors.size()) {
          if (q2[i][acceptors[j]] && !p2BSenderBallot[acceptors[j]][pld.b]) {
            forall = false;
          }
          j = j + 1;
        }
        exists = exists || forall;
        i = i + 1;
      }
      SatQ2[pld.b] = exists;
      send driver, eNext;
    }

    on eSendP1 do (leader : int) {
      b[leader] = b[leader] + M;
      print("sendP1");
      SentP1A[b[leader]] = true;
      if ((b[leader] > highestP1ABallot) && b[leader] <= ballots[ballots.size() - 1]) {
        highestP1ABallot = b[leader];
      }
      pc[leader] = 2;
      send driver, eNext;
    }

    on eCollectP1 do (leader : int) {
      var i : int;
      var j : int;
      var k : int;
      print("collectP1");
      if (highestP1ABallot <= b[leader]) {
        elected[leader] = true;
        i = 0;
        while (i < ballots.size() + M) {
          j = 0;
          while (j < slots.size()) {
            k = 0;
            while (k < vals.size()) {
              if (SentP1B[b[leader]][slots[j]][i][vals[k]]) {
                pVal[leader][slots[j]][i][vals[k]] = true;
              }
              k = k + 1;
            }
            j = j + 1;
          }
          i = i + 1;
        }
      }
      pc[leader] = 1;
      send driver, eNext;
    }

    on eSendP2 do (leader : int) {
      var i : int;
      var j : int;
      var k : int;
      var pVals : seq[(int, int, int)];
      print("sendP2");
      // count cardinality of pVal
      i = 0;
      while (i < ballots.size() + M) {
        j = 0;
        while (j < slots.size()) {
          k = 0;
          while (k < vals.size()) {
            if (pVal[leader][slots[j]][i][vals[k]]) {
              pVals.append((slots[j], i, vals[k]));
            }
            k = k + 1;
          }
          j = j + 1;
        }
        i = i + 1;
      }
      if (pVals.size() == 0) {
        SentP2A[b[leader]][s[leader]][b[leader]][leader] = true;
      } else {
        i = choose(pVals.size() - 1);
        SentP2A[b[leader]][pVals[i].0][pVals[i].1][pVals[i].2] = true;
      }
      pc[leader] = 4;
      send driver, eNext;
    }

    on eCollectP2 do (leader : int) {
      var i : int;
      var vvs : seq[int];
      var vv : int;
      print("collectP2");
      if (highestP1ABallot > b[leader]) {
        elected[leader] = false;
      } else {
        i = 0;
        while (i < vals.size()) {
          if(SentP2B[b[leader]][vals[i]]) {
            vvs.append(vals[i]);
          }
          i = i + 1;
        }
        // choose message
        vv = choose(vvs);
        lv[leader] = vv;
      }
      // Phase 3
      if (elected[leader]) {
        // SendP3
        SentP3A[b[leader]][s[leader]][lv[leader]] = true;
        s[leader] = s[leader] + 1;
      }
      pc[leader] = 0;
      send driver, eNext;
    }
  }
}

machine Main [buffer = queue] {
  var acceptors : seq[int];
  var leaders : seq[int];
  var slots : seq[int];
  var ballots : seq[int];
  var global  : machine;
  start state Init {
    entry {
      var i : int;
      var N : int;
      var M : int;
      var STOP : int;
      var MAXB : int;
      N = 4;
      M = 2;
      STOP = 3;
      MAXB = 5;
      i = 1;
      while (i <= N) {
        acceptors.append(i);
        i = i + 1;
      }
      i = N + 1;
      while (i <= N + M) {
        leaders.append(i);
        i = i + 1;
      }
      i = 1;
      while (i <= STOP) {
        slots.append(i);
        i = i + 1;
      }
      i = 0;
      while (i <= MAXB) {
        ballots.append(i);
        i = i + 1;
      }
      global = new Global(driver=this, acceptors=acceptors, leaders=leaders,
                           slots=slots, ballots=ballots, M=M);
      raise eNext;
    }

    on eNext do {
      send global, eNext;
    }
  }
}
