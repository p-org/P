event eNext;
event UpdateNChain : (node : int, next : int, e : int);
event Propose : (node : int, e : int);
event Vote : (node : int, e : int);

machine Str0(driver: machine, N: int, EMAX: int) [buffer = queue] {
  var exists : map[int, bool];
  var nChain : map[int, seq[int]];
  var Msgs : seq[(chain : seq[int], epoch : int, sender : int)];

  start state Init {
    entry {
      var i : int;
      var chain : seq[int];
      while (i < N) {
        nChain[i] = chain;
        i = i + 1;
      }
      i = 0;
      while (i <= EMAX) {
        exists[i] = false;
        i = i + 1;
      }
      exists[0] = true;
      chain.insert(0, 0);
      Msgs.insert(0, (chain=chain, epoch=0, sender=0));
      Msgs.insert(1, (chain=chain, epoch=0, sender=1));
      Msgs.insert(2, (chain=chain, epoch=0, sender=2));
    }

    on eNext do {
      var i : int;
      var e : int;
      var choices : seq[(int, int, int)];
      while (i < N) {
        e = 0;
        while (e <= EMAX) {
          if ((mod(e, N) == i) && !exists[e]) {
            choices.append((i, 0, e));
          }
          else if (exists[e]) {
            choices.append((i, 1, e));
          }
          e = e + 1;
        }
        i = i + 1;
      }
      if (choices.size() > 0) {
        i = choose(choices.size() - 1);
        raise UpdateNChain, ((node=choices[i].0, next=choices[i].1, e=choices[i].2));
      }
    }
    on UpdateNChain do (pld : (node : int,  next : int, e : int)) {
      var i : int;
      var j : int;
      var emptySeq : seq[int];
      var chains : seq[int];
      var chain : seq[int];
      var maxLen : int;
      var count : int;
      var cond : bool;
      print("update N Chain");
      // first, find max chain length indices
      while (i < Msgs.size()) {
        if(Msgs[i].chain.size() > maxLen) {
          chains = emptySeq;
          maxLen = Msgs[i].chain.size();
        }
        if (Msgs[i].chain.size() == maxLen) {
          chains.append(i);
        }
        i = i + 1;
      }
      chain = Msgs[chains[choose(chains.size() - 1)]].chain;
      i = 0;
      // conditional
      while ((i <= EMAX) && !cond) {
        j = 0;
        count = 0;
        while (j < Msgs.size()) {
          if ((Msgs[j].epoch == i) && (Msgs[j].chain == chain)) {
            count = count + 1;
          }
          j = j + 1;
        }
        if (2 * count > N) {
          cond = true;
        }
        i = i + 1;
      }
      if (cond) {
        nChain[pld.node] = chain;
      } else {
        i = 1;
        while (i < chain.size()) {
          nChain[pld.node].insert(i - 1, chain[i]);
          i = i + 1;
        }
      }
      if (pld.next == 0) {
        raise Propose, (node=pld.node, e=pld.e);
      } else {
        raise Vote, (node=pld.node, e=pld.e);
      }
    }
    on Propose do (pld : (node : int, e : int)) {
      var i : int;
      var chain : seq[int];
      print("propose");
      chain.insert(0, pld.e);
      i = 1;
      while (i - 1 < nChain[pld.node].size()) {
        chain.insert(i, nChain[pld.node][i - 1]);
        i = i + 1;
      }
      Msgs.append((chain=chain, epoch=pld.e, sender=pld.node));
      exists[pld.e] = true;
      send driver, eNext;
    }
    on Vote do (pld : (node : int, e : int)) {
      var i : int;
      var chain : seq[int];
      var choices : seq[int];
      print("vote");
      while (i < Msgs.size()) {
        if (Msgs[i].epoch == pld.e) {
          choices.append(i);
        }
        i = i + 1;
      }
      i = choose(choices.size() - 1);
      chain = Msgs[choices[i]].chain;
      if (chain.size() == nChain[pld.node].size() + 1) {
        if (!((chain=chain, epoch=pld.e, sender=pld.node) in Msgs)) {
          Msgs.append((chain=chain, epoch=pld.e, sender=pld.node));
        }
        exists[pld.e] = true;
        send driver, eNext;
      }
    }
  }
  fun mod (a : int, b : int) : int {
    return (a - b * (a / b));
  }
}

machine Main [buffer = queue] {
  var str0 : machine;
  start state Init {
    entry {
      str0 = new Str0(driver=this, N=3, EMAX=5);
      send str0, eNext;
    }
    on eNext do {
      send str0, eNext;
    }
  }
}
