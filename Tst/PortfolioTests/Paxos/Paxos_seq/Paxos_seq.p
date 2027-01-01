event eSendP1 : int;
event eCollectP1 : int;
event eSendP2 : int;
event eCollectP2 : int;
event eReplyP1 : (acceptor : int, b : int);
event eReplyP2 : (acceptor : int, b : int);
event eRecvP3 : (acceptor : int, b : int);
event eNext;

machine Global(driver: machine, acceptors: seq[int], leaders: seq[int], slots: seq[int], ballots: seq[int], M: int) [buffer = queue] {
  // acceptor
  var maxBal : map[int, int];
  var hVal : map[int, seq[(int, int, int)]];
  var decided : map[int, map[int, set[int]]];
  // leader
  var b : map[int, int];
  var s : map[int, int];
  var elected : map[int, bool];
  var lv : map[int, int];
  var pVal : map[int, seq[(int, int, int)]];
  var pc : map[int, int];
  // quora
  var q1 : seq[seq[int]];
  var q2 : seq[seq[int]];
  // globals
  var SentP1A : set[int];
  var SentP2A : map[int, seq[(int, int, int)]];
  var SentP3A : map[int, seq[(slot : int, dcd : int)]];
  var SentP1B : map[int, seq[(int, int, int)]];
  var SentP2B : map[int, seq[int]];
  var p1BSenderBallot : map[int, map[int, bool]];
  var p2BSenderBallot : map[int, map[int, bool]];
  var SatQ1 : map[int, bool];
  var SatQ2 : map[int, bool];
  var highestP1ABallot : int;

  start state Init {
    entry {
      var i : int;
      var j : int;
      var emptySet : set[int];
      var emptySeq : seq[int];
      var emptySeq2 : seq[(int, int, int)];
      var decidedMap : map[int, set[int]];
      var sentBallots : map[int, bool];
      var sentBallots2 : map[int, bool];
      var sent3As : seq[(slot:int,dcd:int)];
      var valSet : seq[(int, int, int)];
      var q10 : seq[int];
      var q11 : seq[int];
      var q20 : seq[int];
      var q21 : seq[int];
      var q22 : seq[int];
      var q23 : seq[int];
      highestP1ABallot = -1;
      valSet.insert(0, (-1, -1, -1));
      // acceptor initialization
      while (i < slots.size()) {
        decidedMap.insertNew(slots[i], emptySet);
        i = i + 1;
      }
      i = 0;
      while (i < acceptors.size()) {
        maxBal.insertNew(acceptors[i], -1);
        hVal.insertNew(acceptors[i], valSet);
        decided.insertNew(acceptors[i], decidedMap);
        i = i + 1;
      }
      // leader initialization
      i = 0;
      while (i < leaders.size()) {
        b.insertNew(leaders[i], leaders[i] - acceptors.size());
        s.insertNew(leaders[i], 1);
        elected.insertNew(leaders[i], false);
        lv.insertNew(leaders[i], -1);
        pVal.insertNew(leaders[i], valSet);
        pc.insertNew(leaders[i], 0);
        i = i + 1;
      }
      // sent acc msgs
      i = 0;
      SentP1A = emptySet;
      while (i < ballots.size() + M) {
        SentP2A.insertNew(i, emptySeq2);
        SentP3A.insertNew(i, sent3As);
        SentP1B.insertNew(i, emptySeq2);
        SentP2B.insertNew(i, emptySeq);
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
      q10.insert(0, 1);
      q10.insert(1, 2);
      q1.insert(0, q10);
      q11.insert(0, 3);
      q11.insert(1, 4);
      q1.insert(1, q11);
      q20.insert(0, 1);
      q20.insert(1, 3);
      q2.insert(0, q20);
      q21.insert(0, 2);
      q21.insert(1, 4);
      q2.insert(1, q21);
      q22.insert(0, 1);
      q22.insert(1, 4);
      q2.insert(2, q22);
      q23.insert(0, 2);
      q23.insert(1, 3);
      q2.insert(3, q23);
    }

    on eNext do {
      var choices : seq[(int, int, int)];
      var choice : (int, int, int);
      var canReplyP1 : bool;
      var i : int;
      var j : int;
      var k : int;
      while (i < acceptors.size()) {
        j = 0;
        while (j < ballots.size()) {
          if (ballots[j] >= maxBal[acceptors[i]]) {
            if (ballots[j] > maxBal[acceptors[i]] && ballots[j] in SentP1A) {
              choices.append((0, acceptors[i], ballots[j]));
            }
            if (SentP2A[ballots[j]].size() > 0) {
              if (ballots[j] > maxBal[acceptors[i]]) {
                choices.append((1, acceptors[i], ballots[j]));
              } else {
                k = 0;
                while (k < SentP2A[ballots[j]].size()) {
                  if (!(SentP2A[ballots[j]][k] in hVal[acceptors[i]])) {
                    choices.append((1, acceptors[i], ballots[j]));
                  }
                  k = k + 1;
                }
              }
            }
            if (SentP3A[ballots[j]].size() > 0) {
              //canRecvP3.append((acceptors[i], ballots[j]));
              k = 0;
              while (k < SentP3A[ballots[j]].size()) {
                if (!(SentP3A[ballots[j]][k].dcd in
                      decided[acceptors[i]][SentP3A[ballots[j]][k].slot])) {
                  // just run RcvP3 here, since it is independent of everything else
                  decided[acceptors[i]][SentP3A[ballots[j]][k].slot].add(SentP3A[ballots[j]][k].dcd);
                  assert(decided[acceptors[i]][SentP3A[ballots[j]][k].slot].size() == 1);
                  //choices.append((2, acceptors[i], ballots[j]));
                }
                k = k + 1;
              }
            }
          }
          j = j + 1;
        }
        i = i + 1;
      }
      i = 0;
      while (i < leaders.size()) {
        if((pc[leaders[i]] == 0 && ((s[leaders[i]] in slots) && (b[leaders[i]] in ballots))) ||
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
      var exists : bool;
      var forall : bool;
      print("replyP1");
      maxBal[pld.acceptor] = pld.b;
      while (i < hVal[pld.acceptor].size()) {
        if (!(hVal[pld.acceptor][i] in SentP1B[pld.b] )) {
          SentP1B[pld.b].append(hVal[pld.acceptor][i]);
        }
        p1BSenderBallot[pld.acceptor][pld.b] = true;
        i = i + 1;
      }
      // reevaluate SatQ1
      i = 0;
      exists = false;
      while (i < q1.size()) {
        j = 0;
        forall = true;
        while (j < q1[i].size()) {
          if (!p1BSenderBallot[q1[i][j]][pld.b]) {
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
      var choices : seq[(int, int, int)];
      var choice : (int, int, int);
      var exists : bool;
      var forall : bool;
      print("replyP2");
      maxBal[pld.acceptor] = pld.b;
      i = 0;
      while (i < SentP2A[pld.b].size()) {
        if (!(SentP2A[pld.b][i] in hVal[pld.acceptor])) {
          choices.append(SentP2A[pld.b][i]);
        }
        i = i + 1;
      }
      assert(choices.size() != 0);
      choice = choices[choose(choices.size() - 1)];
      if (!(choice in hVal[pld.acceptor])) {
        hVal[pld.acceptor].append(choice);
      }
      if (!(choice.2 in SentP2B[pld.b])) {
        SentP2B[pld.b].append(choice.2);
      }
      p2BSenderBallot[pld.acceptor][pld.b] = true;
      // reevaluate SatQ2
      i = 0;
      exists = false;
      while (i < q2.size()) {
        j = 0;
        forall = true;
        while (j < q2[i].size()) {
          if (!p2BSenderBallot[q2[i][j]][pld.b]) {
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

    on eRecvP3 do (pld : (acceptor : int, b : int)) {
      var choices : seq[(slot : int, dcd : int)];
      var i : int;
      var choice : (slot : int, dcd : int);
      print("recvP3");
      maxBal[pld.acceptor] = pld.b;
      i = 0;
      while (i < SentP3A[pld.b].size()) {
        if (!(SentP3A[pld.b][i].dcd in
              decided[pld.acceptor][SentP3A[pld.b][i].slot])) {
          choices.append(SentP3A[pld.b][i]);
        }
        i = i + 1;
      }
      choice = choices[choose(choices.size() - 1)];
      decided[pld.acceptor][choice.slot].add(choice.dcd);
      assert(decided[pld.acceptor][choice.slot].size() == 1);
      send driver, eNext;
    }

    on eSendP1 do (leader : int) {
      b[leader] = b[leader] + M;
      print("sendP1");
      SentP1A.add(b[leader]);
      if ((b[leader] > highestP1ABallot) && b[leader] <= ballots[ballots.size() - 1]) {
        highestP1ABallot = b[leader];
      }
      pc[leader] = 2;
      send driver, eNext;
    }

    on eCollectP1 do (leader : int) {
      var i : int;
      print("collectP1");
      if (highestP1ABallot <= b[leader]) {
        elected[leader] = true;
        while (i < SentP1B[b[leader]].size()) {
          if (!(SentP1B[b[leader]][i] in pVal[leader])) {
            pVal[leader].append(SentP1B[b[leader]][i]);
          }
          i = i + 1;
        }
      }
      pc[leader] = 1;
      send driver, eNext;
    }

    on eSendP2 do (leader : int) {
      var i : int;
      var pVals : seq[(int, int, int)];
      print("sendP2");
      // count cardinality of pVal
      while (i < pVal[leader].size()) {
        if (pVal[leader][i].0 == s[leader]) {
          pVals.append(pVal[leader][i]);
        }
        i = i + 1;
      }
      if (pVals.size() == 0) {
        if (!((s[leader], b[leader], leader) in SentP2A[b[leader]])) {
          SentP2A[b[leader]].append((s[leader], b[leader], leader));
        }
      } else {
        i = choose(pVals.size() - 1);
        if (!(pVals[i] in SentP2A[b[leader]])) {
          SentP2A[b[leader]].append(pVals[i]);
        }
      }
      pc[leader] = 4;
      send driver, eNext;
    }

    on eCollectP2 do (leader : int) {
      var vv : int;
      print("collectP2");
      if (highestP1ABallot > b[leader]) {
        elected[leader] = false;
      } else {
        // choose message
        vv = SentP2B[b[leader]][choose(SentP2B[b[leader]].size() - 1)];
        lv[leader] = vv;
      }
      // Phase 3
      if (elected[leader]) {
        // SendP3
        if (!((slot=s[leader], dcd=lv[leader]) in SentP3A[b[leader]])) {
          SentP3A[b[leader]].append((slot=s[leader], dcd=lv[leader]));
        }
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
